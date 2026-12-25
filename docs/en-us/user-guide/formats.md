# Supported Formats & Smart Engine

Overview of the 30 archive and image formats supported by **HyperZip**, smart compression/extraction strategies, encoding detection, multi-volume reading, recovery records, and roadmap items.

---

## 1. Supported Formats (30 Total)

| Category | Extensions | Capabilities |
| :--- | :--- | :--- |
| **ZIP container (R/W)** | `.zip` | Store / Deflate / Zstd / BZip2; unencrypted archives are written through a streaming writer (no per-entry temp ZIPs); files ≤ 16 MiB use parallel **libdeflate** batches overlapped with archive writes; files ≥ 16 MiB support **pigz-style multithreaded Deflate** (4 MiB chunks + 32 KiB dictionary carry-over producing one standard Deflate stream) and chunked parallel Zstd (enabled by default, disable with `--no-zip-parallel`); `memmap2` + Rayon parallel extraction with mmap read-ahead, single-write handling for entries < 64 KiB, disk preallocation, and byte-level live progress; AES-256, archive comments, and in-archive add/delete (rebuilds a temporary archive, then atomically replaces the original) |
| **7z container (R/W)** | `.7z` | Native multithreaded LZMA2 (bundled LZMA SDK 26.00, supports prompt cancellation mid-compression and byte-level solid-block progress) / LZMA / BZip2 / PPMd / Zstd; pre-creates directories on extract with buffered parallel batch writes for files ≤ 1 MiB; AES-256, header encryption, and in-archive add/delete (extracts to temp, rebuilds, then atomically replaces the original) |
| **Streaming compound (R/W)** | `.tar`, `.tar.zst`/`.tzst`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2`, `.tar.br`/`.tbr`, `.tar.lz4`/`.tlz4` | Direct pipeline streaming with **zero intermediate `.tar` temp files**; `.tar.gz` uses **pigz-style multithreaded Gzip** (adaptive 128 KiB–1 MiB chunks + 32 KiB dictionary carry-over, one standard Gzip member; preset levels `fast`=3 / `balanced`=6 / `ultra`=9); `.tar.zst` enables Zstd long-distance matching (LDM) in `fast` / `balanced` / `ultra` presets (no custom level, input > 2 MiB) with a window sized to the input (up to 128 MiB); buffered parallel batch writes for files ≤ 1 MiB on extract |
| **Single-stream (R/W)** | `.gz`, `.zst`, `.xz`, `.bz2`, `.lz4`, `.br` | High-speed streaming compression/decompression (including LZ4 Frame & Brotli); `.gz` uses the parallel Gzip writer above; `.zst` enables adaptive-window LDM in `fast` / `balanced` / `ultra` presets (no custom level, input > 2 MiB) |
| **ZIP containers (read by ext/magic)** | `.apk`, `.jar`, `.war`, `.epub`, `.docx`, `.xlsx`, `.pptx`, `.vsix`, `.whl`, `.nupkg`, `.xpi`, `.odt`, `.ods`, `.odp`, `.cbz`, `.crx`, `.xap`, `.kmz`, `.ipa` | Handled as ZIP (including `.z00`–`.z99` splits) without hijacking system file associations |
| **Read-only archives & installers** | `.rar`/`.cbr` (RAR5 encrypted/solid/`.partN.rar`/`.r00`–`.r99` multi-volume), `.cab`, `.lzh`/`.lha`, `.ar`/`.a`/`.lib`, `.deb`, `.cpio`, `.rpm`, `.msi`/`.msp`/`.mst`/`.cfb` (MSI `File`/`Directory`/`Component` exact install tree, embedded/external CABs; generic CFB fallback), `.exe` (7z/RAR/ZIP SFX, **NSIS / Inno Setup per-file directory tree reconstruction**) | Browse, extract, verify, and preview |
| **Read-only images** | `.iso` (**UDF ECMA-167** + ISO 9660 + Joliet), `.wim`/`.esd`/`.swm`, `.dmg`, `.vhd`, `.vhdx` | Prefers UDF for Win10/11 & >4GB ISOs; browse, extract, and preview |

> Extension aliases are recognized as well: `.gzip`, `.zstd`, `.bzip2`, `.brotli`, `.tbz`, `.tar.zstd`; `.r00`–`.r99` and `.z00`–`.z99` are handled as RAR / ZIP volume suffixes.

---

## 2. Smart Compression & Extraction

### 2.1 Smart Store (Skip Already-Compressed Data)

Three checks decide whether an input should be `Store`d instead of wastefully recompressed:

1. **Extension list**: common images, audio/video, archives, and pre-compressed documents/fonts (e.g. `.jpg`, `.png`, `.mp4`, `.zip`, `.pdf`, `.docx`, `.woff2`).
2. **Magic-byte headers**: JPEG, PNG, GIF, WebP, ZIP, 7z, GZ, ZSTD, XZ, BZ2, RAR, LZ4, MKV/WebM, MP4/MOV, FLAC, OGG, MP3 (ID3), WOFF2.
3. **Shannon entropy**: samples the first 4 KiB; when the sample is `>= 1024` bytes and entropy is `> 7.88 bits/byte`, the entry is stored directly.

### 2.2 Solid Type-Cluster Sorting

When creating solid `.7z` archives, inputs are grouped by type to maximize LZMA2 dictionary reuse:

1. Source code (`.rs`, `.c`, `.cpp`, `.py`, `.js`, `.ts`, ...)
2. Markup, config, and text (`.txt`, `.md`, `.json`, `.toml`, `.yaml`, `.xml`, `.log`, ...)
3. Executables and native binaries (`.exe`, `.dll`, `.lib`, `.obj`, `.wasm`, ...)
4. Uncompressed assets and databases (`.bmp`, `.wav`, `.dds`, `.sqlite`, ...)
5. Generic / unknown files
6. Already-compressed media and archives (always placed at the end of the solid stream)

The full sort order is: **directories first → cluster group → extension → base filename (without directory) → full archive path**. Sorting by base filename brings same-series files in different subfolders (e.g. `chunk.001`, `chunk.002`) next to each other for better solid-dictionary matches.

### 2.3 Smart Extract

Before extracting, HyperZip inspects the archive's top-level layout so loose files never scatter across the target folder:

- **Single root folder or a single file**: extract directly into the target directory with no redundant nesting.
- **Multiple loose files/folders**: create `<target>/<archive_stem>/` and strip compound extensions such as `.tar.zst`, `.tar.gz`, or `.zip.001`.

---

## 3. Encoding, Preview, Hashing & Vault

- **Cross-platform encoding sniffing**: auto-detects `UTF-8`, `GBK`, `GB18030`, `Shift-JIS`, `Big5`, and `EUC-KR` filenames; the GUI can re-decode instantly when a manual override is needed.
- **In-memory preview**: press `Space` or double-click without writing plaintext temp files — `←`/`→`/`↑`/`↓` to navigate, supporting highlighted code, JSON, Markdown, images, and binary Hex.
- **One-click hashing & SM2 signing**: multithreaded `BLAKE3` / `SHA-256` / `SM3` / `CRC32` with standard `.sha256` / `.blake3` manifest export and verification; built-in **SM2 + SM3** file signing and verification (CLI `hzip sm2` supports `--key-file`, `HYPERZIP_SM2_SECRET_KEY`, and `--secret-key-stdin`; GUI available inside the Hash dialog).
- **Local encrypted vault**: stores frequently used passwords with Windows DPAPI and can silently auto-try them when opening encrypted archives.

---

## 4. Volumes, Fault Tolerance & Recovery

- **Volumes & direct read**: split by `100MB` / `500MB` / `2GB` / `4GB` / `FAT32` or a custom size; multi-volume archives open transparently **without manual pre-joining**.
- **Standard PAR2 2.0 recovery sets (`.par2`)**: slice-level Reed-Solomon parity (`.par2` index + `.volXX+YY.par2` volumes) that reconstructs damaged or missing data files; available from the CLI (`hzip par2 create` / `verify` / `repair`) and the GUI's Integrity Health panel. Larger workloads (total input ≥ 256 MiB with ≥ 32 recovery blocks) use a **D3D12 GPU compute shader** to accelerate recovery-block generation and repair, falling back to CPU automatically when no suitable GPU is available or below the thresholds; pass `hzip par2 create --no-gpu` to force the CPU path.
- **Corrupt archive salvage**:
  - Three fault policies: `strict` (fail), `skip-corrupt` (skip bad blocks), and `best-effort` (extract as much as possible);
  - For a damaged `.zip` central directory, a raw `PK\x03\x04` local-header scanner salvages the intact entries.

---

## 5. Partial Support & Roadmap

The following features are incomplete in the current version and planned for later releases:

| Module / Format | Current State | Planned |
| :--- | :--- | :--- |
| **`.wim` / `.esd` / `.swm`** | Parses `MSWIM\0\0\0` headers, SWM split-part discovery, lookup table, `FLAG_METADATA` directory trees/UTF-16LE names/timestamps, **Raw / XPRESS / LZX / LZMS (including solid blocks)** decoding, and `manifest.xml` preview | More real-world Win10/11 `install.esd` regression samples and cross-part solid block edge cases |
| **`.exe` installers (NSIS / Inno Setup)** | Per-file directory tree reconstruction: NSIS script bytecode (`EW_EXTRACTFILE`/`SetOutPath`) and Unicode/ANSI string tables with solid/non-solid LZMA, Zlib, BZip2, and Deflate payloads; Inno Setup `[Files]`/`[Dirs]` tables and chunk location tables with Stored/Zlib/LZMA1/LZMA2/BZip2 payloads and checksum verification. Browse, preview, full and selective (file/folder) extraction all supported, with raw block/payload dump fallback for unrecognized layouts | Extraction of password-encrypted Inno installers; manual slice assembly when external `.bin` volumes lack the base executable |
| **`.msi` (advanced)** | Resolves `File` / `Component` / `Directory` tables and `Media` sequence ranges to restore the **exact relative installation directory tree** (`short\|long` long names, `DefaultDir` chains, `TARGETDIR` root); maps File keys to embedded (`#cab`) or adjacent external CAB payloads and uses native FDI sequential decompression for browse, extract, selective extract, and preview. Generic CFB files without MSI tables fall back to OLE / `[MSI-Contents]` view | Patch/transform handling (`.msp` / `.mst`) and component condition / feature-state filtering |
| **`.iso` (UDF) compatibility** | Pure-Rust **UDF (ECMA-167 / 1.02–2.60)** read-only parser (Type 2 Metadata partitions, multiple extents, inline files, ISO 9660/Joliet fallback) | More real-world Win10/11 ISOs, Blu-ray images, and unusual Extended Attributes / Allocation Extent edge cases |
| **`.rar` / RAR5 edges** | Read-only RAR4/RAR5 (encrypted archives/filenames, solid streaming, `.partN.rar` / `.r00` volume discovery, `PasswordRequired`/`WrongPassword` distinction) | Stay read-only (RAR creation is restricted by licensing); add large multi-volume solid encrypted RAR5 regression samples |
| **`.dmg` / `.vhd` / `.vhdx`** | Basic container/partition browsing and raw extraction | DMG compressed blocks (zlib/bzip2/lzfse) per-partition decompression and NTFS/exFAT/FAT32 direct read inside VHD/VHDX |
