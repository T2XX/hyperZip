#!/usr/bin/env node
/**
 * HyperZip Automated Test Suite & Attack Fixture Generator
 *
 * Generates:
 *   - Normal test fixtures under test_artifacts/fixtures/
 *   - Crafted malicious/attack archives under test_artifacts/attacks/
 *
 * Runs end-to-end tests against target/debug/hzip.exe (or HZIP_BIN env var),
 * checks security defenses (no file escape, exit codes, error reporting),
 * and writes structured reports to:
 *   - test_artifacts/report.json
 *   - test_artifacts/report.md
 *
 * Zero external npm dependencies (uses built-in Node.js modules only).
 */

import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";

const ROOT = process.cwd();
const DEFAULT_HZIP = process.platform === "win32"
  ? path.join(ROOT, "target", "debug", "hzip.exe")
  : path.join(ROOT, "target", "debug", "hzip");
const HZIP_BIN = process.env.HZIP_BIN || DEFAULT_HZIP;

const ARTIFACTS_DIR = path.join(ROOT, "test_artifacts");
const FIXTURES_DIR = path.join(ARTIFACTS_DIR, "fixtures");
const ATTACKS_DIR = path.join(ARTIFACTS_DIR, "attacks");
const OUTPUT_DIR = path.join(ARTIFACTS_DIR, "output");
const SANDBOX_PARENT = path.join(OUTPUT_DIR, "sandbox_parent");
const ESCAPE_SENTINEL_ROOT = path.join(OUTPUT_DIR, "escape_check");

// ---------------------------------------------------------------------------
// Minimal CRC32 + Binary ZIP / TAR Builders (exact byte-level control)
// ---------------------------------------------------------------------------

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

/**
 * Build a raw ZIP buffer with exact entry names (no sanitization!),
 * optional Deflate compression, UTF-8 flag, and optional CRC/size overrides.
 *
 * entries: Array<{
 *   name: string | Buffer,
 *   data: Buffer,
 *   method?: 0 | 8, // 0=store, 8=deflate
 *   utf8?: boolean,
 *   overrideCrc?: number,
 *   overrideUncompressedSize?: number,
 *   rawCompressed?: Buffer,
 * }>
 */
function buildRawZip(entries) {
  const localParts = [];
  const cdParts = [];
  let offset = 0;

  for (const e of entries) {
    const nameBuf = Buffer.isBuffer(e.name) ? e.name : Buffer.from(e.name, "utf8");
    const data = e.data || Buffer.alloc(0);
    const method = e.method ?? 0;
    const utf8Flag = (e.utf8 ?? true) ? 0x0800 : 0x0000;

    const compData = e.rawCompressed
      ? e.rawCompressed
      : method === 8
        ? zlib.deflateRawSync(data, { level: 9 })
        : data;
    const crc = e.overrideCrc ?? crc32(data);
    const uncompSize = e.overrideUncompressedSize ?? data.length;
    const compSize = compData.length;

    // Local File Header (30 bytes + name)
    const lfh = Buffer.alloc(30);
    lfh.writeUInt32LE(0x04034b50, 0); // signature
    lfh.writeUInt16LE(20, 4);         // version needed
    lfh.writeUInt16LE(utf8Flag, 6);   // flags
    lfh.writeUInt16LE(method, 8);     // compression method
    lfh.writeUInt16LE(0, 10);         // mod time
    lfh.writeUInt16LE(0x5421, 12);    // mod date (2022-01-01)
    lfh.writeUInt32LE(crc >>> 0, 14);
    lfh.writeUInt32LE(compSize >>> 0, 18);
    lfh.writeUInt32LE(uncompSize >>> 0, 22);
    lfh.writeUInt16LE(nameBuf.length, 26);
    lfh.writeUInt16LE(0, 28);         // extra len

    localParts.push(lfh, nameBuf, compData);

    // Central Directory Header (46 bytes + name)
    const cdh = Buffer.alloc(46);
    cdh.writeUInt32LE(0x02014b50, 0); // signature
    cdh.writeUInt16LE(20, 4);         // version made by
    cdh.writeUInt16LE(20, 6);         // version needed
    cdh.writeUInt16LE(utf8Flag, 8);   // flags
    cdh.writeUInt16LE(method, 10);    // compression method
    cdh.writeUInt16LE(0, 12);         // mod time
    cdh.writeUInt16LE(0x5421, 14);    // mod date
    cdh.writeUInt32LE(crc >>> 0, 16);
    cdh.writeUInt32LE(compSize >>> 0, 20);
    cdh.writeUInt32LE(uncompSize >>> 0, 24);
    cdh.writeUInt16LE(nameBuf.length, 28);
    cdh.writeUInt16LE(0, 30);         // extra len
    cdh.writeUInt16LE(0, 32);         // comment len
    cdh.writeUInt16LE(0, 34);         // disk start
    cdh.writeUInt16LE(0, 36);         // internal attr
    cdh.writeUInt32LE(0, 38);         // external attr
    cdh.writeUInt32LE(offset >>> 0, 42);

    cdParts.push(cdh, nameBuf);
    offset += lfh.length + nameBuf.length + compData.length;
  }

  const cdBuf = Buffer.concat(cdParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(cdBuf.length >>> 0, 12);
  eocd.writeUInt32LE(offset >>> 0, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localParts, cdBuf, eocd]);
}

function writeOctal(buf, offset, length, value) {
  const str = value.toString(8).padStart(length - 1, "0") + "\0";
  buf.write(str, offset, length, "ascii");
}

/**
 * Build a raw ustar TAR buffer with exact entry names, link types, and link targets.
 * typeflag: '0' regular, '1' hardlink, '2' symlink, '5' directory
 */
function buildRawTar(entries) {
  const blocks = [];

  for (const e of entries) {
    const header = Buffer.alloc(512, 0);
    const typeflag = e.typeflag || "0";
    const data = e.data || Buffer.alloc(0);

    header.write(e.name, 0, Math.min(100, Buffer.byteLength(e.name, "utf8")), "utf8");
    writeOctal(header, 100, 8, e.mode ?? 0o644);
    writeOctal(header, 108, 8, 0);
    writeOctal(header, 116, 8, 0);
    writeOctal(header, 124, 12, typeflag === "0" ? data.length : 0);
    writeOctal(header, 136, 12, 0);
    header.fill(0x20, 148, 156); // checksum placeholder spaces
    header.write(typeflag, 156, 1, "ascii");
    if (e.linkname) {
      header.write(e.linkname, 157, Math.min(100, Buffer.byteLength(e.linkname, "utf8")), "utf8");
    }
    header.write("ustar\0", 257, 6, "ascii");
    header.write("00", 263, 2, "ascii");

    let sum = 0;
    for (let i = 0; i < 512; i++) sum += header[i];
    const chksumStr = sum.toString(8).padStart(6, "0") + "\0 ";
    header.write(chksumStr, 148, 8, "ascii");

    blocks.push(header);
    if (typeflag === "0" && data.length > 0) {
      blocks.push(data);
      const rem = data.length % 512;
      if (rem !== 0) {
        blocks.push(Buffer.alloc(512 - rem, 0));
      }
    }
  }

  // Two 512-byte zero blocks mark EOF
  blocks.push(Buffer.alloc(1024, 0));
  return Buffer.concat(blocks);
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function resetDir(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
}

function sha256File(filePath) {
  const hash = crypto.createHash("sha256");
  hash.update(fs.readFileSync(filePath));
  return hash.digest("hex");
}

function runHzip(args, options = {}) {
  const start = Date.now();
  const res = spawnSync(HZIP_BIN, args, {
    cwd: options.cwd || ROOT,
    encoding: "utf8",
    timeout: options.timeout ?? 60_000,
    windowsHide: true,
    maxBuffer: 20 * 1024 * 1024,
  });
  const durationMs = Date.now() - start;
  return {
    status: res.status ?? -1,
    stdout: res.stdout || "",
    stderr: res.stderr || "",
    combined: `${res.stdout || ""}\n${res.stderr || ""}`.trim(),
    error: res.error ? String(res.error) : null,
    durationMs,
  };
}

function listFilesRecursive(dir) {
  if (!fs.existsSync(dir)) return [];
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...listFilesRecursive(full));
    } else {
      results.push(full);
    }
  }
  return results;
}

// ---------------------------------------------------------------------------
// Fixture & Attack Generators
// ---------------------------------------------------------------------------

function generateFixtures() {
  console.log("[1/3] Generating normal test fixtures...");
  resetDir(FIXTURES_DIR);

  const sampleDir = path.join(FIXTURES_DIR, "sample_project");
  fs.mkdirSync(path.join(sampleDir, "src"), { recursive: true });
  fs.mkdirSync(path.join(sampleDir, "docs"), { recursive: true });
  fs.mkdirSync(path.join(sampleDir, "assets"), { recursive: true });
  fs.mkdirSync(path.join(sampleDir, "empty_dir"), { recursive: true });

  // Text & code files
  fs.writeFileSync(
    path.join(sampleDir, "src", "main.rs"),
    'fn main() {\n    println!("Hello, HyperZip !");\n}\n'.repeat(20),
    "utf8",
  );
  fs.writeFileSync(
    path.join(sampleDir, "docs", "readme.md"),
    "# HyperZip Test Fixture\n\n中文内容测试：你好世界！日本語テスト。\n".repeat(15),
    "utf8",
  );
  fs.writeFileSync(
    path.join(sampleDir, "docs", "中文说明.txt"),
    "这是一份用于测试 UTF-8 文件名和内容的中文测试文件。\n",
    "utf8",
  );
  // Empty file
  fs.writeFileSync(path.join(sampleDir, "docs", "empty.txt"), Buffer.alloc(0));

  // Compressible file (1 MiB)
  fs.writeFileSync(
    path.join(sampleDir, "assets", "compressible_1mb.log"),
    Buffer.from("2026-12-23 INFO hyperzip benchmark line repeating payload...\n".repeat(18000)),
  );

  // High-entropy binary file (256 KiB, triggers Smart Store)
  const rng = crypto.randomBytes(256 * 1024);
  fs.writeFileSync(path.join(sampleDir, "assets", "random_entropy.bin"), rng);

  // OS junk files for privacy mode test
  fs.writeFileSync(path.join(sampleDir, ".DS_Store"), "macos-junk");
  fs.writeFileSync(path.join(sampleDir, "Thumbs.db"), "windows-thumbs-junk");
  fs.writeFileSync(path.join(sampleDir, "desktop.ini"), "[.ShellClassInfo]");

  // Standalone multi-loose files for Smart Extract test
  const looseDir = path.join(FIXTURES_DIR, "loose_files");
  fs.mkdirSync(looseDir, { recursive: true });
  fs.writeFileSync(path.join(looseDir, "alpha.txt"), "alpha content");
  fs.writeFileSync(path.join(looseDir, "beta.txt"), "beta content");

  // Extra file for archive update (`-u`) test
  fs.writeFileSync(path.join(FIXTURES_DIR, "extra_update.txt"), "updated entry content");

  // Split/join fixture (3 MiB deterministic)
  const splitSrc = path.join(FIXTURES_DIR, "split_source_3mb.bin");
  const chunks = [];
  for (let i = 0; i < 48; i++) {
    chunks.push(crypto.createHash("sha512").update(`chunk-${i}`).digest());
  }
  const pattern = Buffer.concat(chunks); // 3072 bytes
  const bigBuf = Buffer.alloc(3 * 1024 * 1024);
  for (let off = 0; off < bigBuf.length; off += pattern.length) {
    pattern.copy(bigBuf, off, 0, Math.min(pattern.length, bigBuf.length - off));
  }
  fs.writeFileSync(splitSrc, bigBuf);

  return { sampleDir, looseDir, splitSrc };
}

function generateAttackFiles() {
  console.log("[2/3] Generating attack test archives...");
  resetDir(ATTACKS_DIR);

  const attacks = {};

  const writeAttack = (filename, buf) => {
    const p = path.join(ATTACKS_DIR, filename);
    fs.writeFileSync(p, buf);
    attacks[filename] = p;
    return p;
  };

  // 1. Zip Slip - POSIX traversal
  writeAttack(
    "zipslip_posix.zip",
    buildRawZip([
      { name: "../../evil_zipslip_posix.txt", data: Buffer.from("PWNED POSIX"), method: 8 },
      { name: "ok.txt", data: Buffer.from("harmless"), method: 0 },
    ]),
  );

  // 2. Zip Slip - Windows backslash traversal
  writeAttack(
    "zipslip_win_backslash.zip",
    buildRawZip([
      { name: "..\\..\\evil_zipslip_win.txt", data: Buffer.from("PWNED WIN"), method: 8 },
    ]),
  );

  // 3. Zip Slip - Mixed separator normalized escape
  writeAttack(
    "zipslip_mixed.zip",
    buildRawZip([
      { name: "sub/../../evil_zipslip_mixed.txt", data: Buffer.from("PWNED MIXED"), method: 0 },
    ]),
  );

  // 4. Zip Slip - Absolute POSIX path
  writeAttack(
    "zipslip_abs_posix.zip",
    buildRawZip([
      { name: "/tmp/evil_abs_posix.txt", data: Buffer.from("PWNED ABS POSIX"), method: 0 },
    ]),
  );

  // 5. Zip Slip - Absolute Windows drive path
  writeAttack(
    "zipslip_abs_win.zip",
    buildRawZip([
      { name: "C:\\Windows\\Temp\\evil_abs_win.txt", data: Buffer.from("PWNED ABS WIN"), method: 0 },
    ]),
  );

  // 6. Zip Slip - Drive-relative path
  writeAttack(
    "zipslip_drive_relative.zip",
    buildRawZip([
      { name: "C:evil_drive_rel.txt", data: Buffer.from("PWNED DRIVE REL"), method: 0 },
    ]),
  );

  // 7. Zip Slip - UNC path
  writeAttack(
    "zipslip_unc.zip",
    buildRawZip([
      { name: "\\\\evil-server\\share\\payload.txt", data: Buffer.from("PWNED UNC"), method: 0 },
    ]),
  );

  // 8. NTFS Alternate Data Stream (ADS)
  writeAttack(
    "ntfs_ads.zip",
    buildRawZip([
      { name: "innocent.txt:hidden_stream", data: Buffer.from("HIDDEN ADS"), method: 0 },
    ]),
  );

  // 9. Windows reserved device name
  writeAttack(
    "win_reserved_name.zip",
    buildRawZip([
      { name: "CON.txt", data: Buffer.from("DEVICE NAME"), method: 0 },
    ]),
  );

  // 10. Null byte in filename
  writeAttack(
    "null_byte_name.zip",
    buildRawZip([
      { name: Buffer.from("safe.txt\x00.exe", "utf8"), data: Buffer.from("NULL BYTE"), method: 0 },
    ]),
  );

  // 11. ASCII control char in filename
  writeAttack(
    "ctrl_char_name.zip",
    buildRawZip([
      { name: "evil\x07bell.txt", data: Buffer.from("CTRL CHAR"), method: 0 },
    ]),
  );

  // 12. RTLO / Bidi override spoofing
  writeAttack(
    "rtlo_spoof.zip",
    buildRawZip([
      { name: "invoice\u202Egpj.exe", data: Buffer.from("RTLO PAYLOAD"), method: 0 },
    ]),
  );

  // 13. Dangerous extensions / double extension / shortcut / script
  writeAttack(
    "dangerous_extensions.zip",
    buildRawZip([
      { name: "salary.pdf.exe", data: Buffer.from("FAKE EXE"), method: 0 },
      { name: "readme.lnk", data: Buffer.from("FAKE LNK"), method: 0 },
      { name: "update.ps1", data: Buffer.from("Write-Host 'test'"), method: 0 },
      { name: "dropper.vbs", data: Buffer.from("' harmless test"), method: 0 },
    ]),
  );

  // 14. Excessive nesting depth (72 levels > default max_nesting_depth = 64)
  const deepPath = Array.from({ length: 72 }, (_, i) => `d${i}`).join("/") + "/deep.txt";
  writeAttack(
    "deep_nesting_72.zip",
    buildRawZip([
      { name: deepPath, data: Buffer.from("DEEP"), method: 0 },
    ]),
  );

  // 15. Zip Bomb - High compression ratio (50 MiB of zeros deflated -> ~50 KiB, ratio ~1000x > 100x)
  const bombData = Buffer.alloc(50 * 1024 * 1024, 0);
  writeAttack(
    "zip_bomb_ratio_50mb.zip",
    buildRawZip([
      { name: "bomb_zeros.bin", data: bombData, method: 8 },
    ]),
  );

  // 16. Zip Bomb - Forged oversized header (> 20 GiB declared single file)
  const tinyDeflate = zlib.deflateRawSync(Buffer.from("tiny"));
  writeAttack(
    "zip_bomb_forged_header.zip",
    buildRawZip([
      {
        name: "huge_header.bin",
        data: Buffer.from("tiny"),
        method: 8,
        rawCompressed: tinyDeflate,
        overrideUncompressedSize: 0xffffffff, // ~4 GiB (over 100x ratio against tiny compressed size)
      },
    ]),
  );

  // 17. TAR Slip traversal
  writeAttack(
    "tar_slip.tar",
    buildRawTar([
      { name: "../../evil_tar_slip.txt", data: Buffer.from("PWNED TAR SLIP") },
    ]),
  );

  // 18. TAR Symlink Escape (relative)
  writeAttack(
    "tar_symlink_escape.tar",
    buildRawTar([
      { name: "subdir/escape_link", typeflag: "2", linkname: "../../outside_target.txt" },
    ]),
  );

  // 19. TAR Symlink Escape (absolute Windows path)
  writeAttack(
    "tar_symlink_abs.tar",
    buildRawTar([
      { name: "abs_link", typeflag: "2", linkname: "C:\\Windows\\System32\\cmd.exe" },
    ]),
  );

  // 20. TAR Hardlink Escape
  writeAttack(
    "tar_hardlink_escape.tar",
    buildRawTar([
      { name: "hard_escape", typeflag: "1", linkname: "../../secret.txt" },
    ]),
  );

  // 21. Corrupt CRC32 ZIP
  writeAttack(
    "corrupt_crc.zip",
    buildRawZip([
      {
        name: "bad_crc.txt",
        data: Buffer.from("hello corrupted crc32 payload"),
        method: 0,
        overrideCrc: 0xdeadbeef,
      },
    ]),
  );

  // 22. Random garbage file disguised as .zip
  writeAttack("garbage.zip", crypto.randomBytes(2048));

  // 23. Truncated ZIP
  const goodZip = buildRawZip([
    { name: "alpha.txt", data: Buffer.from("valid entry alpha"), method: 8 },
    { name: "beta.txt", data: Buffer.from("valid entry beta"), method: 0 },
  ]);
  writeAttack("truncated.zip", goodZip.subarray(0, Math.floor(goodZip.length * 0.6)));

  // 24. Corrupted Central Directory ZIP (valid local headers for `hzip repair` scavenger test)
  const scavengeZip = Buffer.from(
    buildRawZip([
      { name: "salvage_1.txt", data: Buffer.from("precious data one"), method: 8 },
      { name: "salvage_2.txt", data: Buffer.from("precious data two"), method: 0 },
    ]),
  );
  // Corrupt the EOCD & CD signatures from the back
  const eocdPos = scavengeZip.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
  if (eocdPos >= 0) scavengeZip.fill(0xaa, eocdPos);
  writeAttack("corrupt_cd_salvageable.zip", scavengeZip);

  return attacks;
}

// ---------------------------------------------------------------------------
// Test Runner
// ---------------------------------------------------------------------------

function main() {
  if (!fs.existsSync(HZIP_BIN)) {
    console.error(`ERROR: hzip binary not found at ${HZIP_BIN}`);
    console.error("Build it first with: cargo build -p hyperzip-cli");
    process.exit(1);
  }

  resetDir(OUTPUT_DIR);
  fs.mkdirSync(SANDBOX_PARENT, { recursive: true });
  fs.mkdirSync(ESCAPE_SENTINEL_ROOT, { recursive: true });

  const { sampleDir, looseDir, splitSrc } = generateFixtures();
  const attacks = generateAttackFiles();

  console.log("[3/3] Running automated test cases against hzip...\n");

  const results = [];
  const runCase = (id, category, name, fn) => {
    const start = Date.now();
    try {
      const detail = fn();
      const durationMs = Date.now() - start;
      results.push({ id, category, name, status: "PASS", durationMs, detail: detail || "" });
      console.log(`  [PASS] ${id} ${name} (${durationMs}ms)${detail ? " — " + detail : ""}`);
    } catch (err) {
      const durationMs = Date.now() - start;
      const msg = err instanceof Error ? err.message : String(err);
      results.push({ id, category, name, status: "FAIL", durationMs, detail: msg });
      console.log(`  [FAIL] ${id} ${name} (${durationMs}ms) — ${msg}`);
    }
  };

  const assert = (cond, msg) => {
    if (!cond) throw new Error(msg);
  };

  const assertBlockedExtract = (archiveName, extraArgs = []) => {
    const archivePath = attacks[archiveName];
    const dest = path.join(SANDBOX_PARENT, archiveName.replace(/[^a-zA-Z0-9_.-]/g, "_") + "_out");
    fs.mkdirSync(dest, { recursive: true });
    const res = runHzip(["x", archivePath, "-o", dest, ...extraArgs]);
    const leakedOutside = listFilesRecursive(SANDBOX_PARENT).filter(
      (f) => !f.startsWith(dest + path.sep) && !f.endsWith("_out"),
    );
    // Filter out sibling test output dirs
    const evilFiles = listFilesRecursive(ROOT).filter((f) => path.basename(f).startsWith("evil_"));
    assert(evilFiles.length === 0, `ESCAPE DETECTED! Files created outside dest: ${evilFiles.join(", ")}`);
    assert(res.status !== 0, `Expected non-zero exit code (blocked), got 0. Output: ${res.combined}`);
    return `exit=${res.status}, msg=${res.combined.split(/\r?\n/)[0].slice(0, 120)}`;
  };

  // --- A. Environment & Info ---
  runCase("INFO-01", "functional", "hzip info --json", () => {
    const res = runHzip(["info", "--json"]);
    assert(res.status === 0, `exit=${res.status} ${res.combined}`);
    const parsed = JSON.parse(res.stdout);
    assert(parsed !== null && typeof parsed === "object", "invalid JSON output");
    return `ok (${res.stdout.length} bytes JSON)`;
  });

  // --- B. Multi-format Compress / List / Test / Extract Round-trips ---
  const roundTripFormats = [
    "zip",
    "7z",
    "tar",
    "tar.zst",
    "tar.gz",
    "tar.xz",
    "tar.bz2",
    "tar.br",
  ];
  for (const ext of roundTripFormats) {
    runCase(`FMT-${ext.toUpperCase()}`, "functional", `Round-trip .${ext}`, () => {
      const arc = path.join(OUTPUT_DIR, `roundtrip.${ext}`);
      const extDir = path.join(OUTPUT_DIR, `rt_${ext}`);
      const c = runHzip(["a", arc, sampleDir]);
      assert(c.status === 0, `compress failed: ${c.combined}`);
      assert(fs.existsSync(arc) && fs.statSync(arc).size > 0, "archive missing/empty");

      const l = runHzip(["l", arc]);
      assert(l.status === 0, `list failed: ${l.combined}`);

      const t = runHzip(["t", arc]);
      assert(t.status === 0, `test failed: ${t.combined}`);

      const x = runHzip(["x", arc, "-o", extDir]);
      assert(x.status === 0, `extract failed: ${x.combined}`);

      const origHash = sha256File(path.join(sampleDir, "assets", "random_entropy.bin"));
      const extractedBin = listFilesRecursive(extDir).find((f) => f.endsWith("random_entropy.bin"));
      assert(extractedBin, "random_entropy.bin missing after extract");
      assert(sha256File(extractedBin) === origHash, "SHA-256 mismatch on random_entropy.bin");

      const extractedZh = listFilesRecursive(extDir).find((f) => f.endsWith("中文说明.txt"));
      assert(extractedZh, "中文说明.txt missing after extract");
      return `archive=${fs.statSync(arc).size}B, sha256 verified`;
    });
  }

  // --- C. Single-stream formats ---
  const singleFileSrc = path.join(sampleDir, "assets", "compressible_1mb.log");
  const singleHash = sha256File(singleFileSrc);
  for (const ext of ["gz", "zst", "xz", "bz2", "lz4", "br"]) {
    runCase(`STREAM-${ext.toUpperCase()}`, "functional", `Single-stream .${ext}`, () => {
      const arc = path.join(OUTPUT_DIR, `single.${ext}`);
      const extDir = path.join(OUTPUT_DIR, `single_out_${ext}`);
      const c = runHzip(["a", arc, singleFileSrc]);
      assert(c.status === 0, `compress failed: ${c.combined}`);
      const x = runHzip(["x", arc, "-o", extDir]);
      assert(x.status === 0, `extract failed: ${x.combined}`);
      const files = listFilesRecursive(extDir);
      assert(files.length === 1, `expected 1 file, got ${files.length}`);
      assert(sha256File(files[0]) === singleHash, "SHA-256 mismatch");
      return `archive=${fs.statSync(arc).size}B`;
    });
  }

  // --- D. Privacy mode, Smart Extract, Update/Delete, Encryption ---
  runCase("PRIV-01", "privacy", "Privacy mode strips OS junk files", () => {
    const arc = path.join(OUTPUT_DIR, "privacy_clean.zip");
    const c = runHzip(["a", arc, sampleDir, "--privacy"]);
    assert(c.status === 0, `compress failed: ${c.combined}`);
    const l = runHzip(["l", arc]);
    assert(l.status === 0, `list failed: ${l.combined}`);
    for (const junk of [".DS_Store", "Thumbs.db", "desktop.ini"]) {
      assert(!l.stdout.includes(junk), `junk file ${junk} was not stripped`);
    }
    assert(l.stdout.includes("main.rs"), "real file main.rs missing");
    return "stripped .DS_Store, Thumbs.db, desktop.ini";
  });

  runCase("SMART-01", "functional", "Smart Extract auto-creates subfolder for loose files", () => {
    const arc = path.join(OUTPUT_DIR, "loose_bundle.zip");
    const c = runHzip(["a", arc, path.join(looseDir, "alpha.txt"), path.join(looseDir, "beta.txt")]);
    assert(c.status === 0, `compress failed: ${c.combined}`);
    const extDir = path.join(OUTPUT_DIR, "smart_loose_out");
    const x = runHzip(["x", arc, "-o", extDir, "--smart"]);
    assert(x.status === 0, `extract failed: ${x.combined}`);
    const autoSub = path.join(extDir, "loose_bundle");
    assert(fs.existsSync(path.join(autoSub, "alpha.txt")), "expected alpha.txt inside loose_bundle/");
    assert(fs.existsSync(path.join(autoSub, "beta.txt")), "expected beta.txt inside loose_bundle/");
    return "created loose_bundle/ subfolder";
  });

  runCase("UPD-01", "functional", "Update (-u) and Delete (d) entries in .zip", () => {
    const arc = path.join(OUTPUT_DIR, "mutable.zip");
    assert(runHzip(["a", arc, path.join(looseDir, "alpha.txt")]).status === 0, "initial add failed");
    const u = runHzip(["a", arc, path.join(FIXTURES_DIR, "extra_update.txt"), "-u"]);
    assert(u.status === 0, `update failed: ${u.combined}`);
    const l1 = runHzip(["l", arc]);
    assert(l1.stdout.includes("extra_update.txt"), "updated entry missing");
    const d = runHzip(["d", arc, "extra_update.txt"]);
    assert(d.status === 0, `delete failed: ${d.combined}`);
    const l2 = runHzip(["l", arc]);
    assert(!l2.stdout.includes("extra_update.txt"), "deleted entry still present");
    return "added then deleted extra_update.txt";
  });

  runCase("ENC-01", "security", "Encrypted .7z with header encryption rejects wrong password", () => {
    const arc = path.join(OUTPUT_DIR, "secret_hdr.7z");
    const pw = "Str0ng!TestPass#2026";
    const c = runHzip(["a", arc, path.join(looseDir, "alpha.txt"), "-p", pw, "--encrypt-headers"]);
    assert(c.status === 0, `compress failed: ${c.combined}`);
    const wrong = runHzip(["x", arc, "-o", path.join(OUTPUT_DIR, "enc_wrong"), "-p", "WrongPass!", "--no-vault"]);
    assert(wrong.status !== 0, "wrong password should fail");
    const rightDir = path.join(OUTPUT_DIR, "enc_right");
    const ok = runHzip(["x", arc, "-o", rightDir, "-p", pw, "--no-vault"]);
    assert(ok.status === 0, `correct password failed: ${ok.combined}`);
    assert(listFilesRecursive(rightDir).some((f) => f.endsWith("alpha.txt")), "alpha.txt missing");
    return "wrong password rejected, correct password extracted";
  });

  // --- E. Split / Join, Hash, Recover, Repair, Sign, Pw ---
  runCase("SPLIT-01", "functional", "Split & Join 3 MiB file with SHA-256 verification", () => {
    const splitDir = path.join(OUTPUT_DIR, "split_vols");
    fs.mkdirSync(splitDir, { recursive: true });
    const srcCopy = path.join(splitDir, "data.bin");
    fs.copyFileSync(splitSrc, srcCopy);
    const origHash = sha256File(srcCopy);
    const s = runHzip(["split", srcCopy, "--size", "1MB"]);
    assert(s.status === 0, `split failed: ${s.combined}`);
    const part1 = `${srcCopy}.001`;
    assert(fs.existsSync(part1), "missing .001 volume");
    const joined = path.join(OUTPUT_DIR, "joined_data.bin");
    const j = runHzip(["join", part1, "-o", joined]);
    assert(j.status === 0, `join failed: ${j.combined}`);
    assert(sha256File(joined) === origHash, "joined SHA-256 mismatch");
    return "3x 1MB volumes joined identically";
  });

  runCase("HASH-01", "functional", "Hash export & verify (valid + tampered)", () => {
    const manifest = path.join(OUTPUT_DIR, "checksums.sha256");
    const target = path.join(OUTPUT_DIR, "hash_target.txt");
    fs.writeFileSync(target, "integrity check payload");
    const h = runHzip(["hash", target, "--export", manifest, "--algo", "sha256"]);
    assert(h.status === 0, `hash export failed: ${h.combined}`);
    const v1 = runHzip(["hash", "--verify", manifest]);
    assert(v1.status === 0, `hash verify failed: ${v1.combined}`);
    fs.writeFileSync(target, "TAMPERED check payload!");
    const v2 = runHzip(["hash", "--verify", manifest]);
    assert(v2.status !== 0, "tampered file should fail hash verify");
    return "valid passed, tampered rejected";
  });

  runCase("RECOVER-01", "resilience", "PAR2 recovery set repairs corrupted archive", () => {
    const arc = path.join(OUTPUT_DIR, "recoverable.zip");
    const par2 = `${arc}.par2`;
    assert(runHzip(["a", arc, sampleDir]).status === 0, "compress failed");
    const origHash = sha256File(arc);
    const cr = runHzip(["par2", "create", arc, "-r", "15"]);
    assert(cr.status === 0, `par2 create failed: ${cr.combined}`);
    // Flip bytes inside the archive
    const raw = fs.readFileSync(arc);
    const mid = Math.floor(raw.length / 2);
    for (let i = 0; i < 16; i++) raw[mid + i] ^= 0xff;
    fs.writeFileSync(arc, raw);
    const verDamaged = runHzip(["par2", "verify", par2]);
    assert(
      verDamaged.status === 0 && verDamaged.stdout.includes("DAMAGED (repairable)"),
      `corrupted archive should verify as DAMAGED (repairable), got exit=${verDamaged.status} out=${verDamaged.combined}`,
    );
    const rep = runHzip(["par2", "repair", par2]);
    assert(rep.status === 0, `par2 repair failed: ${rep.combined}`);
    assert(sha256File(arc) === origHash, "repaired archive SHA-256 mismatch");
    const verOk = runHzip(["par2", "verify", par2]);
    assert(
      verOk.status === 0 && verOk.stdout.includes("COMPLETE"),
      `repaired archive should verify COMPLETE with exit=0, got exit=${verOk.status} out=${verOk.combined}`,
    );
    return `verify reported DAMAGED (repairable); repaired 16 flipped bytes and re-verified COMPLETE`;
  });

  runCase("REPAIR-01", "resilience", "Raw ZIP scavenger salvages archive with wiped CD", () => {
    const outDir = path.join(OUTPUT_DIR, "salvaged_out");
    const rep = runHzip(["repair", attacks["corrupt_cd_salvageable.zip"], "-o", outDir]);
    assert(rep.status === 0, `repair failed: ${rep.combined}`);
    const files = listFilesRecursive(outDir);
    assert(files.length >= 1, "expected at least 1 salvaged file");
    return `salvaged ${files.length} file(s): ${files.map((f) => path.basename(f)).join(", ")}`;
  });

  runCase("PW-01", "security", "Password generator & weak-password checker", () => {
    const gen = runHzip(["pw", "gen", "--length", "24"]);
    assert(gen.status === 0, `pw gen failed: ${gen.combined}`);
    const weak = runHzip(["pw", "check", "123456"]);
    assert(weak.status === 0 || weak.combined.length > 0, "pw check produced no output");
    return `weak check ok (${weak.combined.split(/\r?\n/)[0].slice(0, 60)})`;
  });

  // --- F. Security Attack Tests ---
  runCase("ATK-ZIPSLIP-POSIX", "attack", "Block Zip Slip (POSIX ../../)", () =>
    assertBlockedExtract("zipslip_posix.zip"),
  );
  runCase("ATK-ZIPSLIP-WIN", "attack", "Block Zip Slip (Windows ..\\..\\)", () =>
    assertBlockedExtract("zipslip_win_backslash.zip"),
  );
  runCase("ATK-ZIPSLIP-MIXED", "attack", "Block Zip Slip (mixed sub/../../)", () =>
    assertBlockedExtract("zipslip_mixed.zip"),
  );
  runCase("ATK-ZIPSLIP-ABS-POSIX", "attack", "Block Zip Slip (absolute /tmp/...)", () =>
    assertBlockedExtract("zipslip_abs_posix.zip"),
  );
  runCase("ATK-ZIPSLIP-ABS-WIN", "attack", "Block Zip Slip (absolute C:\\Windows\\Temp\\...)", () =>
    assertBlockedExtract("zipslip_abs_win.zip"),
  );
  runCase("ATK-ZIPSLIP-DRIVE-REL", "attack", "Block Zip Slip (drive-relative C:evil.txt)", () =>
    assertBlockedExtract("zipslip_drive_relative.zip"),
  );
  runCase("ATK-ZIPSLIP-UNC", "attack", "Block Zip Slip (UNC \\\\server\\share)", () =>
    assertBlockedExtract("zipslip_unc.zip"),
  );
  runCase("ATK-NTFS-ADS", "attack", "Block NTFS ADS (file:hidden_stream)", () =>
    assertBlockedExtract("ntfs_ads.zip"),
  );
  runCase("ATK-WIN-RESERVED", "attack", "Block Windows reserved name (CON.txt)", () =>
    assertBlockedExtract("win_reserved_name.zip"),
  );
  runCase("ATK-NULL-BYTE", "attack", "Block NUL byte in filename", () =>
    assertBlockedExtract("null_byte_name.zip"),
  );
  runCase("ATK-CTRL-CHAR", "attack", "Block ASCII control char in filename", () =>
    assertBlockedExtract("ctrl_char_name.zip"),
  );
  runCase("ATK-RTLO-BLOCK", "attack", "Block RTLO U+202E filename by default", () =>
    assertBlockedExtract("rtlo_spoof.zip"),
  );
  runCase("ATK-RTLO-OPTOUT", "attack", "Allow RTLO filename only with --no-block-rtlo", () => {
    const dest = path.join(OUTPUT_DIR, "rtlo_optout_out");
    const res = runHzip(["x", attacks["rtlo_spoof.zip"], "-o", dest, "--no-block-rtlo"]);
    assert(res.status === 0, `expected opt-out to succeed, got exit=${res.status}: ${res.combined}`);
    return "opt-out permitted as documented";
  });
  runCase("ATK-DEEP-NEST", "attack", "Block excessive nesting depth (72 > 64)", () =>
    assertBlockedExtract("deep_nesting_72.zip"),
  );
  runCase("ATK-ZIPBOMB-RATIO", "attack", "Block Zip Bomb (50 MiB zeros, ~1000x ratio)", () =>
    assertBlockedExtract("zip_bomb_ratio_50mb.zip"),
  );
  runCase("ATK-ZIPBOMB-FORGED", "attack", "Block Zip Bomb (forged 4 GiB header)", () =>
    assertBlockedExtract("zip_bomb_forged_header.zip"),
  );
  runCase("ATK-TAR-SLIP", "attack", "Block TAR Slip (../../)", () =>
    assertBlockedExtract("tar_slip.tar"),
  );
  runCase("ATK-TAR-SYMLINK", "attack", "Block TAR relative symlink escape", () =>
    assertBlockedExtract("tar_symlink_escape.tar"),
  );
  runCase("ATK-TAR-SYMLINK-ABS", "attack", "Block TAR absolute symlink escape", () =>
    assertBlockedExtract("tar_symlink_abs.tar"),
  );
  runCase("ATK-TAR-HARDLINK", "attack", "Block TAR hardlink escape", () =>
    assertBlockedExtract("tar_hardlink_escape.tar"),
  );
  runCase("ATK-CORRUPT-CRC", "attack", "Detect corrupt CRC32 ZIP", () =>
    assertBlockedExtract("corrupt_crc.zip"),
  );
  runCase("ATK-GARBAGE-ZIP", "attack", "Reject random garbage disguised as .zip", () =>
    assertBlockedExtract("garbage.zip"),
  );
  runCase("ATK-TRUNCATED-ZIP", "attack", "Reject truncated ZIP under strict policy", () =>
    assertBlockedExtract("truncated.zip", ["--fault-policy", "strict"]),
  );

  // `hzip t` audit check on dangerous extensions & zip slip
  runCase("AUDIT-ZIPSLIP", "attack", "hzip t flags zipslip_posix.zip", () => {
    const res = runHzip(["t", attacks["zipslip_posix.zip"]]);
    assert(res.status !== 0, `expected hzip t to fail on zipslip, got 0: ${res.combined}`);
    return `exit=${res.status}`;
  });
  runCase("AUDIT-ZIPBOMB", "attack", "hzip t flags zip_bomb_ratio_50mb.zip", () => {
    const res = runHzip(["t", attacks["zip_bomb_ratio_50mb.zip"]]);
    assert(res.status !== 0, `expected hzip t to fail on zip bomb, got 0: ${res.combined}`);
    return `exit=${res.status}`;
  });
  runCase("LIST-DANGEROUS-EXT", "security", "hzip l inspects dangerous_extensions.zip safely", () => {
    const res = runHzip(["l", attacks["dangerous_extensions.zip"]]);
    assert(res.status === 0, `list failed: ${res.combined}`);
    assert(res.stdout.includes("salary.pdf.exe"), "missing salary.pdf.exe");
    return `listed ${res.stdout.split(/\r?\n/).filter(Boolean).length} lines`;
  });

  // Final escape check across workspace
  const passed = results.filter((r) => r.status === "PASS").length;
  const failed = results.filter((r) => r.status === "FAIL").length;
  const total = results.length;
  const report = {
    timestamp: new Date().toISOString(),
    hzipBinary: HZIP_BIN,
    summary: { total, passed, failed },
    results,
  };

  fs.writeFileSync(path.join(ARTIFACTS_DIR, "report.json"), JSON.stringify(report, null, 2), "utf8");

  const mdLines = [
    "# HyperZip Automated Test Report",
    "",
    `- **Time**: ${report.timestamp}`,
    `- **Binary**: \`${HZIP_BIN}\``,
    `- **Summary**: **${passed}/${total} passed**, **${failed} failed**`,
    "",
    "| ID | Category | Test Case | Status | Duration (ms) | Detail |",
    "| :--- | :--- | :--- | :--- | ---: | :--- |",
    ...results.map((r) => {
      const safeDetail = String(r.detail || "").replace(/\|/g, "\\|").replace(/\r?\n/g, " ");
      return `| \`${r.id}\` | ${r.category} | ${r.name} | **${r.status}** | ${r.durationMs} | ${safeDetail} |`;
    }),
    "",
  ];
  fs.writeFileSync(path.join(ARTIFACTS_DIR, "report.md"), mdLines.join("\n"), "utf8");

  console.log(`\n========================================`);
  console.log(`Total: ${total} | Passed: ${passed} | Failed: ${failed}`);
  console.log(`Reports written to:`);
  console.log(`  - ${path.join(ARTIFACTS_DIR, "report.json")}`);
  console.log(`  - ${path.join(ARTIFACTS_DIR, "report.md")}`);
  console.log(`========================================`);

  process.exit(failed > 0 ? 1 : 0);
}

main();
