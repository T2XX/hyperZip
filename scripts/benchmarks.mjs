#!/usr/bin/env node
/**
 * HyperZip Host Benchmark Runner & Environment Registry
 *
 * Runs `hzip --json bench ...` on the host machine, automatically collects
 * host hardware/OS, toolchain, Git state, and binary metadata, writes a
 * detailed per-run JSON + Markdown report, and appends the run to the
 * persistent benchmark ledger:
 *
 *   benchmarks/history.jsonl          (machine-readable append-only index)
 *   benchmarks/HISTORY.md             (human-readable comparison table)
 *   benchmarks/runs/<run_id>.json     (full structured record)
 *   benchmarks/runs/<run_id>.md       (per-run detailed report + delta)
 *
 * Zero external npm dependencies (built-in Node.js modules only).
 *
 * Usage examples:
 *   node scripts/benchmarks.mjs
 *   node scripts/benchmarks.mjs --build --label after-lzma2-ffi --rounds 3
 *   node scripts/benchmarks.mjs --formats zip,7z,tar.zst --presets fast,balanced
 *   node scripts/benchmarks.mjs --input ./my-corpus --note "real project tree"
 *   node scripts/benchmarks.mjs --list
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";

const ROOT = process.cwd();
const EXE_EXT = process.platform === "win32" ? ".exe" : "";

function printHelp() {
  console.log(`HyperZip Host Benchmark Runner & Environment Registry

Usage:
  node scripts/benchmarks.mjs [options]

Options:
  --bin <path>            Path to hzip binary (default: env HZIP_BIN, else target/release/hzip${EXE_EXT})
  --build                 Build hyperzip-cli before running (release by default, debug with --debug)
  --debug                 Prefer/build debug binary instead of release
  --label <name>          Short label for this run (e.g. baseline, v2.1-rc1, lzma2-ffi)
  --note <text>           Free-text note recorded in the run report
  --small-files <n>       Synthetic 4 KiB file count when --input is omitted (default: 4000)
  --formats <list>        Comma-separated formats (e.g. zip,7z,tar.zst,tar.gz)
  --presets <list>        Comma-separated presets: fast,balanced,ultra
  --levels <list>         Comma-separated explicit levels (e.g. 1,5,9; conflicts with --presets)
  --input <path>          Benchmark a custom file or directory instead of the synthetic corpus
  --rounds <n>            Rounds per format/level combination (default: 1)
  --threads <n>           Worker thread count (-j) passed to hzip
  --core-mode <mode>      CPU core scheduling mode: all | p-only | e-only
  --skip-extract          Skip extraction timing
  --out-dir <dir>         Output registry directory (default: benchmarks)
  --no-register           Do not append to history.jsonl / HISTORY.md
  --list                  Print recorded runs from history.jsonl and exit
  -h, --help              Show this help message
`);
}

function parseArgs(argv) {
  const opts = {
    bin: process.env.HZIP_BIN || null,
    build: false,
    debug: false,
    label: null,
    note: null,
    smallFiles: null,
    formats: null,
    presets: null,
    levels: null,
    input: null,
    rounds: null,
    threads: null,
    coreMode: null,
    skipExtract: false,
    outDir: path.join(ROOT, "benchmarks"),
    noRegister: false,
    list: false,
    help: false,
  };

  const requireValue = (flag, i) => {
    if (i + 1 >= argv.length) {
      throw new Error(`Missing value for ${flag}`);
    }
    return argv[i + 1];
  };

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    switch (arg) {
      case "--bin":
        opts.bin = path.resolve(requireValue(arg, i++));
        break;
      case "--build":
        opts.build = true;
        break;
      case "--debug":
        opts.debug = true;
        break;
      case "--label":
        opts.label = requireValue(arg, i++).trim();
        break;
      case "--note":
        opts.note = requireValue(arg, i++).trim();
        break;
      case "--small-files":
        opts.smallFiles = parsePositiveInt(arg, requireValue(arg, i++));
        break;
      case "--formats":
        opts.formats = requireValue(arg, i++).trim();
        break;
      case "--presets":
        opts.presets = requireValue(arg, i++).trim();
        break;
      case "--levels":
        opts.levels = requireValue(arg, i++).trim();
        break;
      case "--input":
        opts.input = path.resolve(requireValue(arg, i++));
        break;
      case "--rounds":
        opts.rounds = parsePositiveInt(arg, requireValue(arg, i++));
        break;
      case "--threads":
        opts.threads = parsePositiveInt(arg, requireValue(arg, i++));
        break;
      case "--core-mode": {
        const mode = requireValue(arg, i++).trim();
        if (!["all", "p-only", "e-only"].includes(mode)) {
          throw new Error(`Invalid --core-mode '${mode}' (expected: all | p-only | e-only)`);
        }
        opts.coreMode = mode;
        break;
      }
      case "--skip-extract":
        opts.skipExtract = true;
        break;
      case "--out-dir":
        opts.outDir = path.resolve(requireValue(arg, i++));
        break;
      case "--no-register":
        opts.noRegister = true;
        break;
      case "--list":
        opts.list = true;
        break;
      case "-h":
      case "--help":
        opts.help = true;
        break;
      default:
        throw new Error(`Unknown option: ${arg} (use --help for usage)`);
    }
  }

  if (opts.presets && opts.levels) {
    throw new Error("--presets and --levels cannot be used together");
  }
  return opts;
}

function parsePositiveInt(flag, raw) {
  const n = Number(raw);
  if (!Number.isInteger(n) || n < 1) {
    throw new Error(`${flag} must be a positive integer (got '${raw}')`);
  }
  return n;
}

function runCmd(cmd, args, options = {}) {
  const res = spawnSync(cmd, args, {
    cwd: ROOT,
    encoding: "utf8",
    windowsHide: true,
    ...options,
  });
  return {
    ok: res.status === 0,
    status: res.status,
    stdout: (res.stdout || "").trim(),
    stderr: (res.stderr || "").trim(),
    error: res.error ? res.error.message : null,
  };
}

function sanitizeSlug(raw) {
  return raw
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return "-";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx++;
  }
  return idx === 0 ? `${Math.round(value)} ${units[idx]}` : `${value.toFixed(2)} ${units[idx]}`;
}

function formatGiB(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return "-";
  return `${(bytes / (1024 ** 3)).toFixed(1)} GiB`;
}

function formatTimestampLocal(date) {
  const pad = (n) => String(n).padStart(2, "0");
  return [
    `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`,
    `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`,
  ].join(" ");
}

function formatRunTimestamp(date) {
  const pad = (n) => String(n).padStart(2, "0");
  return [
    date.getFullYear(),
    pad(date.getMonth() + 1),
    pad(date.getDate()),
    "_",
    pad(date.getHours()),
    pad(date.getMinutes()),
    pad(date.getSeconds()),
  ].join("");
}

function sha256File(filePath) {
  const hash = crypto.createHash("sha256");
  hash.update(fs.readFileSync(filePath));
  return hash.digest("hex");
}

function resolveBinary(opts) {
  if (opts.bin) return opts.bin;
  const releaseBin = path.join(ROOT, "target", "release", `hzip${EXE_EXT}`);
  const debugBin = path.join(ROOT, "target", "debug", `hzip${EXE_EXT}`);
  if (opts.debug) return debugBin;
  if (fs.existsSync(releaseBin)) return releaseBin;
  if (fs.existsSync(debugBin)) {
    console.warn(`[warn] Release binary not found (${releaseBin}); falling back to debug binary.`);
    return debugBin;
  }
  return releaseBin;
}

function inferProfile(binPath) {
  const norm = binPath.replace(/\\/g, "/").toLowerCase();
  if (norm.includes("/target/release/")) return "release";
  if (norm.includes("/target/debug/")) return "debug";
  return "custom";
}

function buildBinary(opts) {
  const cargoArgs = ["build", "-p", "hyperzip-cli"];
  if (!opts.debug) cargoArgs.push("--release");
  console.log(`[build] cargo ${cargoArgs.join(" ")}`);
  const res = spawnSync("cargo", cargoArgs, {
    cwd: ROOT,
    stdio: "inherit",
    windowsHide: true,
  });
  if (res.status !== 0) {
    throw new Error(`cargo build failed with exit code ${res.status}`);
  }
}

function getWindowsPowerPlan() {
  if (process.platform !== "win32") return null;
  const res = runCmd("powercfg", ["/getactivescheme"]);
  if (!res.ok || !res.stdout) return null;
  const m = res.stdout.match(/\(([^)]+)\)\s*$/);
  return m ? m[1].trim() : res.stdout;
}

function getDiskInfo(targetPath) {
  try {
    if (typeof fs.statfsSync !== "function") return null;
    const probe = fs.existsSync(targetPath) ? targetPath : path.dirname(targetPath);
    const stat = fs.statfsSync(probe);
    const blockSize = Number(stat.bsize);
    const totalBytes = Number(stat.blocks) * blockSize;
    const freeBytes = Number(stat.bavail) * blockSize;
    return {
      total_bytes: totalBytes,
      free_bytes: freeBytes,
      total_human: formatGiB(totalBytes),
      free_human: formatGiB(freeBytes),
    };
  } catch {
    return null;
  }
}

function collectHostEnvironment(outDir) {
  const cpus = os.cpus() || [];
  const firstCpu = cpus[0] || {};
  const cpuModel = (firstCpu.model || "Unknown CPU").trim().replace(/\s+/g, " ");
  const rustc = runCmd("rustc", ["--version"]);
  const cargo = runCmd("cargo", ["--version"]);

  let osVersion = null;
  try {
    osVersion = typeof os.version === "function" ? os.version() : null;
  } catch {
    osVersion = null;
  }

  return {
    hostname: os.hostname(),
    os: {
      platform: os.platform(),
      type: os.type(),
      release: os.release(),
      version: osVersion,
      arch: os.arch(),
      endianness: os.endianness(),
    },
    cpu: {
      model: cpuModel,
      logical_cores: cpus.length,
      base_speed_mhz: firstCpu.speed || null,
    },
    memory: {
      total_bytes: os.totalmem(),
      free_bytes: os.freemem(),
      total_human: formatGiB(os.totalmem()),
      free_human: formatGiB(os.freemem()),
    },
    power_plan: getWindowsPowerPlan(),
    disk_workspace: getDiskInfo(ROOT),
    disk_output: getDiskInfo(outDir),
    node_version: process.version,
    rustc_version: rustc.ok ? rustc.stdout : null,
    cargo_version: cargo.ok ? cargo.stdout : null,
  };
}

function collectGitInfo() {
  const sha = runCmd("git", ["rev-parse", "HEAD"]);
  if (!sha.ok) {
    return { available: false };
  }
  const shortSha = runCmd("git", ["rev-parse", "--short", "HEAD"]);
  const branch = runCmd("git", ["rev-parse", "--abbrev-ref", "HEAD"]);
  const subject = runCmd("git", ["log", "-1", "--format=%s"]);
  const commitDate = runCmd("git", ["log", "-1", "--format=%cI"]);
  const status = runCmd("git", ["status", "--porcelain"]);
  const dirtyLines = status.ok && status.stdout
    ? status.stdout.split(/\r?\n/).filter(Boolean)
    : [];

  return {
    available: true,
    branch: branch.ok ? branch.stdout : null,
    commit: sha.stdout,
    short_commit: shortSha.ok ? shortSha.stdout : sha.stdout.slice(0, 7),
    subject: subject.ok ? subject.stdout : null,
    commit_date: commitDate.ok ? commitDate.stdout : null,
    dirty: dirtyLines.length > 0,
    dirty_files_count: dirtyLines.length,
  };
}

function collectBinaryInfo(binPath) {
  const stat = fs.statSync(binPath);
  const versionRes = runCmd(binPath, ["--version"]);
  return {
    path: binPath,
    relative_path: path.relative(ROOT, binPath).replace(/\\/g, "/"),
    profile: inferProfile(binPath),
    cli_version: versionRes.ok ? versionRes.stdout : null,
    size_bytes: stat.size,
    size_human: formatBytes(stat.size),
    modified_at: stat.mtime.toISOString(),
    sha256: sha256File(binPath),
  };
}

function summarizeResults(hzipData) {
  const rows = hzipData?.comparison?.rows || [];
  const levelLabel = (r) => (r.level !== null && r.level !== undefined ? `L${r.level}` : r.preset);

  let bestRatio = null;
  let fastestCompress = null;
  let fastestExtract = null;

  for (const r of rows) {
    if (!bestRatio || r.ratio_percent < bestRatio.ratio_percent) {
      bestRatio = {
        format: r.format,
        codec: r.codec,
        level: levelLabel(r),
        ratio_percent: r.ratio_percent,
        savings_percent: r.savings_percent,
        archive_bytes: r.archive_bytes,
      };
    }
    if (!fastestCompress || r.compress_ms < fastestCompress.compress_ms) {
      fastestCompress = {
        format: r.format,
        codec: r.codec,
        level: levelLabel(r),
        compress_ms: r.compress_ms,
        compress_mb_s: r.compress_mb_s,
      };
    }
    if (r.extract_ms !== null && r.extract_ms !== undefined) {
      if (!fastestExtract || r.extract_ms < fastestExtract.extract_ms) {
        fastestExtract = {
          format: r.format,
          codec: r.codec,
          level: levelLabel(r),
          extract_ms: r.extract_ms,
          extract_mb_s: r.extract_mb_s,
        };
      }
    }
  }

  return {
    total_input_bytes: hzipData?.comparison?.total_input_bytes ?? hzipData?.total_bytes ?? 0,
    cases_count: rows.length,
    best_ratio: bestRatio,
    fastest_compress: fastestCompress,
    fastest_extract: fastestExtract,
    baseline: {
      zip_compress_ms: hzipData?.zip_compress_ms ?? null,
      zip_parallel_extract_ms: hzipData?.zip_parallel_extract_ms ?? null,
      zip_single_thread_extract_ms: hzipData?.zip_single_thread_extract_ms ?? null,
      parallel_speedup_x: hzipData?.parallel_speedup_x ?? null,
      tar_zst_stream_ms: hzipData?.tar_zst_stream_ms ?? null,
      tar_zst_bytes: hzipData?.tar_zst_bytes ?? null,
      blake3_32mb_mb_per_sec: hzipData?.blake3_32mb_mb_per_sec ?? null,
    },
  };
}

function loadHistory(historyJsonlPath) {
  if (!fs.existsSync(historyJsonlPath)) return [];
  const raw = fs.readFileSync(historyJsonlPath, "utf8");
  const items = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      items.push(JSON.parse(trimmed));
    } catch {
      // Skip malformed line without breaking history rendering
    }
  }
  return items;
}

function formatDeltaPct(curr, prev, lowerIsBetter = false) {
  if (curr === null || curr === undefined || prev === null || prev === undefined || prev === 0) {
    return null;
  }
  const pct = ((curr - prev) / prev) * 100;
  const sign = pct > 0 ? "+" : "";
  const improved = lowerIsBetter ? pct < 0 : pct > 0;
  const tag = Math.abs(pct) < 0.5 ? "same" : improved ? "better" : "slower";
  return `${sign}${pct.toFixed(1)}% (${tag})`;
}

function computeDeltas(currentSummary, prevEntry) {
  if (!prevEntry?.summary) return [];
  const cb = currentSummary.baseline || {};
  const pb = prevEntry.summary.baseline || {};
  const items = [];

  const pushMetric = (name, curr, prev, unit, lowerIsBetter = false) => {
    const delta = formatDeltaPct(curr, prev, lowerIsBetter);
    if (!delta) return;
    items.push({
      metric: name,
      previous: typeof prev === "number" ? `${prev.toFixed(1)} ${unit}` : String(prev),
      current: typeof curr === "number" ? `${curr.toFixed(1)} ${unit}` : String(curr),
      delta,
    });
  };

  pushMetric("ZIP Compress", cb.zip_compress_ms, pb.zip_compress_ms, "ms", true);
  pushMetric("ZIP Parallel Extract", cb.zip_parallel_extract_ms, pb.zip_parallel_extract_ms, "ms", true);
  pushMetric("ZIP Single-Thread Extract", cb.zip_single_thread_extract_ms, pb.zip_single_thread_extract_ms, "ms", true);
  pushMetric("Parallel Speedup", cb.parallel_speedup_x, pb.parallel_speedup_x, "x", false);
  pushMetric("TAR.ZST Streaming", cb.tar_zst_stream_ms, pb.tar_zst_stream_ms, "ms", true);
  pushMetric("BLAKE3+SHA256+CRC32 (32 MB)", cb.blake3_32mb_mb_per_sec, pb.blake3_32mb_mb_per_sec, "MB/s", false);
  return items;
}

function escapeMd(text) {
  return String(text ?? "-").replace(/\|/g, "\\|").replace(/\r?\n/g, " ");
}

function renderRunMarkdown(record, prevEntry, deltas) {
  const env = record.environment;
  const git = record.git;
  const bin = record.binary;
  const cmp = record.results.comparison || {};
  const rows = cmp.rows || [];
  const b = record.summary.baseline || {};

  const lines = [];
  lines.push(`# HyperZip Benchmark Run: \`${record.run_id}\``);
  lines.push("");
  if (record.label) lines.push(`- **Label**: ${record.label}`);
  if (record.note) lines.push(`- **Note**: ${record.note}`);
  lines.push(`- **Recorded at**: ${record.local_time} (\`${record.timestamp}\`)`);
  lines.push(`- **Command**: \`${record.command}\``);
  lines.push("");

  lines.push("## Host Environment");
  lines.push("");
  lines.push("| Field | Value |");
  lines.push("| --- | --- |");
  lines.push(`| Hostname | \`${escapeMd(env.hostname)}\` |`);
  lines.push(`| OS | ${escapeMd(`${env.os.type} ${env.os.release} (${env.os.arch})${env.os.version ? ` — ${env.os.version}` : ""}`)} |`);
  lines.push(`| CPU | ${escapeMd(env.cpu.model)} |`);
  lines.push(`| Logical Cores | ${env.cpu.logical_cores}${env.cpu.base_speed_mhz ? ` (${env.cpu.base_speed_mhz} MHz)` : ""} |`);
  lines.push(`| Memory | ${env.memory.total_human} total / ${env.memory.free_human} free |`);
  if (env.power_plan) lines.push(`| Power Plan | ${escapeMd(env.power_plan)} |`);
  if (env.disk_workspace) lines.push(`| Workspace Disk Free | ${env.disk_workspace.free_human} / ${env.disk_workspace.total_human} |`);
  lines.push(`| Node.js | ${escapeMd(env.node_version)} |`);
  if (env.rustc_version) lines.push(`| rustc | ${escapeMd(env.rustc_version)} |`);
  if (env.cargo_version) lines.push(`| cargo | ${escapeMd(env.cargo_version)} |`);
  lines.push("");

  lines.push("## Build & Git Metadata");
  lines.push("");
  lines.push("| Field | Value |");
  lines.push("| --- | --- |");
  if (git.available) {
    const dirtyTag = git.dirty ? `dirty (${git.dirty_files_count} files)` : "clean";
    lines.push(`| Git Commit | \`${git.short_commit}\` on \`${escapeMd(git.branch)}\` (${dirtyTag}) |`);
    lines.push(`| Commit Subject | ${escapeMd(git.subject)} |`);
    lines.push(`| Commit Date | \`${escapeMd(git.commit_date)}\` |`);
  } else {
    lines.push(`| Git | unavailable |`);
  }
  lines.push(`| Binary | \`${escapeMd(bin.relative_path)}\` (${bin.profile}) |`);
  if (bin.cli_version) lines.push(`| CLI Version | ${escapeMd(bin.cli_version)} |`);
  lines.push(`| Binary Size | ${bin.size_human} (${bin.size_bytes} bytes) |`);
  lines.push(`| Binary SHA-256 | \`${bin.sha256}\` |`);
  lines.push("");

  lines.push("## Format & Level Matrix");
  lines.push("");
  lines.push(`- **Input**: ${cmp.input || "-"} (${formatBytes(cmp.total_input_bytes || 0)})`);
  lines.push(`- **Threads**: ${cmp.threads ?? "auto"} | **Core mode**: ${cmp.core_mode || "All"} | **Rounds**: ${cmp.rounds ?? 1}`);
  lines.push("");
  lines.push("| Format | Codec | Level/Preset | Archive Size | Ratio | Savings | Comp ms | Comp MB/s | Ext ms | Ext MB/s |");
  lines.push("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
  for (const r of rows) {
    const lv = r.level !== null && r.level !== undefined ? `L${r.level}` : r.preset;
    lines.push(
      `| \`${r.format}\` | ${r.codec} | ${lv} | ${formatBytes(r.archive_bytes)} | ${r.ratio_percent.toFixed(2)}% | ${r.savings_percent.toFixed(2)}% | ${r.compress_ms.toFixed(2)} | ${r.compress_mb_s.toFixed(2)} | ${r.extract_ms != null ? r.extract_ms.toFixed(2) : "-"} | ${r.extract_mb_s != null ? r.extract_mb_s.toFixed(2) : "-"} |`,
    );
  }
  lines.push("");

  lines.push("## Engine Micro-Benchmark Baseline");
  lines.push("");
  lines.push("| Metric | Value |");
  lines.push("| --- | --- |");
  lines.push(`| ZIP Compress (Fast) | ${b.zip_compress_ms ?? "-"} ms |`);
  lines.push(`| ZIP Parallel Extract (mmap) | ${b.zip_parallel_extract_ms ?? "-"} ms |`);
  lines.push(`| ZIP Single-Thread Extract | ${b.zip_single_thread_extract_ms ?? "-"} ms |`);
  lines.push(`| Parallel Speedup | ${b.parallel_speedup_x != null ? `${b.parallel_speedup_x.toFixed(2)}x` : "-"} |`);
  lines.push(`| TAR.ZST Streaming | ${b.tar_zst_stream_ms ?? "-"} ms (${b.tar_zst_bytes != null ? formatBytes(b.tar_zst_bytes) : "-"}) |`);
  lines.push(`| BLAKE3+SHA256+CRC32 (32 MB) | ${b.blake3_32mb_mb_per_sec != null ? `${b.blake3_32mb_mb_per_sec.toFixed(1)} MB/s` : "-"} |`);
  lines.push("");

  if (prevEntry && deltas.length > 0) {
    lines.push(`## Delta vs Previous Run (\`${prevEntry.run_id}\`)`);
    lines.push("");
    lines.push("| Metric | Previous | Current | Change |");
    lines.push("| --- | ---: | ---: | --- |");
    for (const d of deltas) {
      lines.push(`| ${d.metric} | ${d.previous} | ${d.current} | ${d.delta} |`);
    }
    lines.push("");
  }

  return `${lines.join("\n")}\n`;
}

function renderHistoryMarkdown(history) {
  const lines = [];
  lines.push("# HyperZip Benchmark History");
  lines.push("");
  lines.push("Auto-generated by `node scripts/benchmarks.mjs`. Do not edit manually.");
  lines.push("");
  lines.push("| Date | Label | Commit | Profile | Host / CPU | Parallel Speedup | BLAKE3 32MB | Best Ratio | Fastest Comp | Fastest Ext | Report |");
  lines.push("| --- | --- | --- | --- | --- | ---: | ---: | --- | --- | --- | --- |");

  for (const e of [...history].reverse()) {
    const commit = e.git_short_commit
      ? `\`${e.git_short_commit}\`${e.git_dirty ? "*" : ""}`
      : "-";
    const host = `${e.os_platform}/${e.os_arch} · ${e.cpu_cores}T · ${e.memory_total_human}`;
    const b = e.summary?.baseline || {};
    const best = e.summary?.best_ratio
      ? `.${e.summary.best_ratio.format} (${e.summary.best_ratio.level}) ${e.summary.best_ratio.ratio_percent.toFixed(2)}%`
      : "-";
    const fComp = e.summary?.fastest_compress
      ? `.${e.summary.fastest_compress.format} (${e.summary.fastest_compress.level}) ${e.summary.fastest_compress.compress_mb_s.toFixed(0)} MB/s`
      : "-";
    const fExt = e.summary?.fastest_extract
      ? `.${e.summary.fastest_extract.format} (${e.summary.fastest_extract.level}) ${e.summary.fastest_extract.extract_mb_s.toFixed(0)} MB/s`
      : "-";
    const link = `[md](${e.report_md}) / [json](${e.report_json})`;
    lines.push(
      `| ${escapeMd(e.local_time)} | ${escapeMd(e.label || "-")} | ${commit} | ${escapeMd(e.profile)} | ${escapeMd(host)} | ${b.parallel_speedup_x != null ? `${b.parallel_speedup_x.toFixed(2)}x` : "-"} | ${b.blake3_32mb_mb_per_sec != null ? `${b.blake3_32mb_mb_per_sec.toFixed(0)} MB/s` : "-"} | ${escapeMd(best)} | ${escapeMd(fComp)} | ${escapeMd(fExt)} | ${link} |`,
    );
  }
  lines.push("");
  return `${lines.join("\n")}\n`;
}

function listHistory(outDir) {
  const historyPath = path.join(outDir, "history.jsonl");
  const history = loadHistory(historyPath);
  if (history.length === 0) {
    console.log(`No benchmark runs recorded yet in ${historyPath}`);
    return;
  }
  console.log(`Recorded runs (${history.length}) in ${outDir}:\n`);
  for (const e of history) {
    const commit = e.git_short_commit ? `${e.git_short_commit}${e.git_dirty ? "*" : ""}` : "no-git";
    const speedup = e.summary?.baseline?.parallel_speedup_x != null
      ? `${e.summary.baseline.parallel_speedup_x.toFixed(2)}x`
      : "-";
    const blake3 = e.summary?.baseline?.blake3_32mb_mb_per_sec != null
      ? `${e.summary.baseline.blake3_32mb_mb_per_sec.toFixed(0)} MB/s`
      : "-";
    console.log(
      `  ${e.local_time}  ${e.run_id}  [${e.profile} ${commit}]  speedup=${speedup}  blake3=${blake3}${e.label ? `  (${e.label})` : ""}`,
    );
  }
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    return;
  }
  if (opts.list) {
    listHistory(opts.outDir);
    return;
  }

  if (opts.build) {
    buildBinary(opts);
  }

  const binPath = resolveBinary(opts);
  if (!fs.existsSync(binPath)) {
    throw new Error(
      `hzip binary not found at ${binPath}. Build it with 'cargo build --release -p hyperzip-cli' or pass --build / --bin <path>.`,
    );
  }

  if (opts.input && !fs.existsSync(opts.input)) {
    throw new Error(`--input path does not exist: ${opts.input}`);
  }

  const hzipArgs = ["--json"];
  if (opts.threads !== null) hzipArgs.push("-j", String(opts.threads));
  if (opts.coreMode !== null) hzipArgs.push("--core-mode", opts.coreMode);
  hzipArgs.push("bench");
  if (opts.smallFiles !== null) hzipArgs.push("--small-files", String(opts.smallFiles));
  if (opts.formats) hzipArgs.push("--formats", opts.formats);
  if (opts.presets) hzipArgs.push("--presets", opts.presets);
  if (opts.levels) hzipArgs.push("--levels", opts.levels);
  if (opts.input) hzipArgs.push("--input", opts.input);
  if (opts.rounds !== null) hzipArgs.push("--rounds", String(opts.rounds));
  if (opts.skipExtract) hzipArgs.push("--skip-extract");

  const startedAt = new Date();
  const git = collectGitInfo();
  const binary = collectBinaryInfo(binPath);
  const environment = collectHostEnvironment(opts.outDir);

  console.log(`[env]  ${environment.os.type} ${environment.os.release} (${environment.os.arch}) | ${environment.cpu.model} (${environment.cpu.logical_cores}T) | ${environment.memory.total_human}`);
  console.log(`[bin]  ${binary.relative_path} (${binary.profile}) | sha256:${binary.sha256.slice(0, 12)}`);
  if (git.available) {
    console.log(`[git]  ${git.short_commit} on ${git.branch} (${git.dirty ? `dirty: ${git.dirty_files_count} files` : "clean"})`);
  }
  console.log(`[run]  ${path.basename(binPath)} ${hzipArgs.join(" ")}`);

  const runRes = spawnSync(binPath, hzipArgs, {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    windowsHide: true,
  });

  if (runRes.stderr) {
    process.stderr.write(runRes.stderr);
  }
  if (runRes.status !== 0) {
    throw new Error(`hzip bench failed with exit code ${runRes.status}`);
  }

  let hzipData;
  try {
    hzipData = JSON.parse(runRes.stdout);
  } catch (err) {
    throw new Error(`Failed to parse hzip bench JSON output: ${err.message}\n${runRes.stdout.slice(0, 500)}`);
  }

  const labelSlug = opts.label ? `_${sanitizeSlug(opts.label)}` : "";
  const gitSlug = git.available && git.short_commit ? `_${git.short_commit}` : "";
  const runId = `${formatRunTimestamp(startedAt)}${gitSlug}${labelSlug}`;

  const summary = summarizeResults(hzipData);
  const historyJsonlPath = path.join(opts.outDir, "history.jsonl");
  const historyMdPath = path.join(opts.outDir, "HISTORY.md");
  const runsDir = path.join(opts.outDir, "runs");
  const prevHistory = loadHistory(historyJsonlPath);
  const prevEntry = prevHistory.length > 0 ? prevHistory[prevHistory.length - 1] : null;
  const deltas = computeDeltas(summary, prevEntry);

  const record = {
    schema_version: 1,
    run_id: runId,
    timestamp: startedAt.toISOString(),
    local_time: formatTimestampLocal(startedAt),
    label: opts.label,
    note: opts.note,
    command: `${binary.relative_path} ${hzipArgs.join(" ")}`,
    options: {
      small_files: opts.smallFiles,
      formats: opts.formats,
      presets: opts.presets,
      levels: opts.levels,
      input: opts.input,
      rounds: opts.rounds ?? 1,
      threads: opts.threads,
      core_mode: opts.coreMode ?? "all",
      skip_extract: opts.skipExtract,
    },
    environment,
    git,
    binary,
    summary,
    deltas_vs_previous: prevEntry ? { previous_run_id: prevEntry.run_id, metrics: deltas } : null,
    results: hzipData,
  };

  console.log("\n=== Benchmark Summary ===");
  if (summary.best_ratio) {
    console.log(`  Best ratio:        .${summary.best_ratio.format} (${summary.best_ratio.level}) -> ${summary.best_ratio.ratio_percent.toFixed(2)}% of input`);
  }
  if (summary.fastest_compress) {
    console.log(`  Fastest compress:  .${summary.fastest_compress.format} (${summary.fastest_compress.level}) -> ${summary.fastest_compress.compress_mb_s.toFixed(1)} MB/s (${summary.fastest_compress.compress_ms.toFixed(1)} ms)`);
  }
  if (summary.fastest_extract) {
    console.log(`  Fastest extract:   .${summary.fastest_extract.format} (${summary.fastest_extract.level}) -> ${summary.fastest_extract.extract_mb_s.toFixed(1)} MB/s (${summary.fastest_extract.extract_ms.toFixed(1)} ms)`);
  }
  const b = summary.baseline;
  console.log(`  ZIP parallel ext:  ${b.zip_parallel_extract_ms ?? "-"} ms (vs ${b.zip_single_thread_extract_ms ?? "-"} ms ST, ${b.parallel_speedup_x != null ? b.parallel_speedup_x.toFixed(2) : "-"}x)`);
  console.log(`  BLAKE3 32 MB:      ${b.blake3_32mb_mb_per_sec != null ? b.blake3_32mb_mb_per_sec.toFixed(1) : "-"} MB/s`);

  if (prevEntry && deltas.length > 0) {
    console.log(`\n=== Delta vs ${prevEntry.run_id} ===`);
    for (const d of deltas) {
      console.log(`  ${d.metric.padEnd(28)} ${d.previous.padStart(12)} -> ${d.current.padStart(12)}  ${d.delta}`);
    }
  }

  if (!opts.noRegister) {
    fs.mkdirSync(runsDir, { recursive: true });
    const runJsonPath = path.join(runsDir, `${runId}.json`);
    const runMdPath = path.join(runsDir, `${runId}.md`);
    fs.writeFileSync(runJsonPath, `${JSON.stringify(record, null, 2)}\n`, "utf8");
    fs.writeFileSync(runMdPath, renderRunMarkdown(record, prevEntry, deltas), "utf8");

    const historyEntry = {
      run_id: runId,
      timestamp: record.timestamp,
      local_time: record.local_time,
      label: record.label,
      profile: binary.profile,
      git_short_commit: git.available ? git.short_commit : null,
      git_dirty: git.available ? git.dirty : null,
      os_platform: environment.os.platform,
      os_arch: environment.os.arch,
      cpu_model: environment.cpu.model,
      cpu_cores: environment.cpu.logical_cores,
      memory_total_human: environment.memory.total_human,
      summary,
      report_json: `runs/${runId}.json`,
      report_md: `runs/${runId}.md`,
    };
    fs.appendFileSync(historyJsonlPath, `${JSON.stringify(historyEntry)}\n`, "utf8");

    const updatedHistory = [...prevHistory, historyEntry];
    fs.writeFileSync(historyMdPath, renderHistoryMarkdown(updatedHistory), "utf8");

    console.log(`\n[saved] ${path.relative(ROOT, runJsonPath)}`);
    console.log(`[saved] ${path.relative(ROOT, runMdPath)}`);
    console.log(`[index] ${path.relative(ROOT, historyJsonlPath)}`);
    console.log(`[index] ${path.relative(ROOT, historyMdPath)}`);
  }
}

try {
  main();
} catch (err) {
  console.error(`[error] ${err.message}`);
  process.exit(1);
}
