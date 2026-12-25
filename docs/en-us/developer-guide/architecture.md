# System Architecture

This document describes the repository layout, workspace layering, source modules, lock-free pipeline, hardware scheduling, security guards, and Windows 10/11 shell integration of **HyperZip**.

---

## 1. Repository Structure & Workspace Layering

```text
hyperZip/
├── .cargo/config.toml              # crates mirror (rsproxy.cn) + Windows static CRT config
├── assets/                         # Vector icon (hyperzip.svg), PNG, and multi-resolution .ico
├── crates/
│   ├── hyperzip-win/               # Windows native layer: SIMD/P-E core scheduling, DPAPI, NTFS prealloc, taskbar progress, drag-drop, DWM accent, shell registration
│   ├── hyperzip-core/              # Core engine: 30 formats, pipeline scheduler, security shield, encoding sniff, PAR2 recovery sets, split volumes, hashing, shared config
│   ├── hyperzip-shell/             # Windows 11 IExplorerCommand native context menu COM DLL
│   ├── hyperzip-cli/               # `hzip.exe` CLI (supports NDJSON progress output)
│   └── hyperzip-gui/               # `hyperzip.exe` desktop app (egui / eframe GPU UI, zero WebView)
├── .github/                        # `workflows/ci.yml`, `release.yml`, `fuzz.yml`, and contribution templates
├── docs/                           # Documentation: `en-us/` and `zh-cn/`, each split into `user-guide/` and `developer-guide/`
├── fuzz/                           # `cargo-fuzz` targets
├── packaging/                      # WiX MSI (`hyperzip.wxs`) and Winget (`hyperzip.winget.yaml`)
└── scripts/                        # Automation scripts: test suite (`automated_test_suite.mjs`), benchmark runner (`benchmarks.mjs`)
```

```mermaid
flowchart TD
    GUI["hyperzip-gui (HyperZip.exe)<br/>egui / eframe Native GPU UI"]
    CLI["hyperzip-cli (hzip.exe)<br/>clap CLI + NDJSON"]
    SHELL["hyperzip-shell (hyperzip_shell.dll)<br/>Win11 IExplorerCommand COM"]
    CORE["hyperzip-core<br/>30 Formats · Security Shield · Config/DPAPI"]
    WIN["hyperzip-win<br/>SIMD / P-E Cores · DPAPI · DWM Accent · Registry"]

    GUI --> CORE
    GUI --> WIN
    CLI --> CORE
    CLI --> WIN
    SHELL --> WIN
    CORE --> WIN
```

---

## 2. Crate & Module Responsibilities

### `crates/hyperzip-win`
- `cpu.rs`: runtime SIMD detection (`AVX-512` / `AVX2` / `SSE4.2` / `AES-NI` / `PCLMULQDQ` / `NEON`), P/E-core topology detection, and thread CPU-set binding.
- `dpapi.rs`: local password encryption via `CryptProtectData` / `CryptUnprotectData`.
- `fs_io.rs`: NTFS preallocation (`SetFilePointerEx` + `SetEndOfFile`; only for files ≥ 64 KiB, opens files directly first and only falls back to `create_dir_all` when the parent is missing), `open_sequential_read` (`FILE_FLAG_SEQUENTIAL_SCAN` cache hint), `precreate_directories` (deduplicated, parent-first batch directory creation), and `prefetch_mmap_slice` (asynchronous kernel read-ahead of `memmap2` archives via `PrefetchVirtualMemory`).
- `gf16_gpu.rs`: Direct3D 12 compute-shader acceleration for GF(2^16) slice accumulation (the PAR2 `R = M * D` matrix multiply), with 4-bit split-table coefficients in shared memory, 16 output rows accumulated per thread, and two ping-pong GPU slots overlapping upload/compute/readback; callers fall back to the CPU path when D3D12 is unavailable or a GPU step fails.
- `taskbar.rs`: `ITaskbarList3` taskbar progress sync.
- `drag_drop.rs`: virtual file drag-out via `IDataObject` + `CFSTR_FILEDESCRIPTORW` + `IStream`.
- `clipboard.rs`: `CF_HDROP` clipboard file read/write (`set_clipboard_files` / `read_clipboard_files`).
- `shell_reg.rs`: per-user (`HKCU`) context menu and file association registration.
- `shell_batch.rs`: cross-process batch coalescer for multi-select static Explorer verbs.
- `theme.rs`: Windows dark/light detection, DWM accent color, and DPI queries.
- `motw.rs`: Mark of the Web (`:Zone.Identifier`) read, write, and extraction propagation.
- `av_scan.rs`: AMSI in-memory buffer scanning (`amsi.dll` module, function table, and `AmsiInitialize` context cached once per process via `OnceLock`, opening only a lightweight session per scan) and Windows Defender (`MpCmdRun.exe`) integration.
- `hello.rs`: Windows Hello biometric/PIN gate via `credui.dll`.
- `power.rs`: delayed shutdown / restart / hibernate for the auto-shutdown-on-queue-finish feature.
- `lzms.rs`: OS Compression API (`cabinet.dll`) LZMS decompression used by `.wim` / `.esd`.
- `toast.rs`: best-effort Windows Toast notifications via a short-lived PowerShell process.

### `crates/hyperzip-core`
- `engine.rs` + `engine/`: `HyperEngine` facade (`list` / `compress` / `extract` / `test` / `modify` / `repair`), split into `compress.rs`, `extract.rs`, `input.rs`, and `modify.rs`.
- `formats/` (format backends plus `resolve_smart_extract_dir`):
  - `zip_engine.rs` + `zip_engine/`: `.zip` (`zip_engine.rs` holds shared helpers and public re-exports; `zip_engine/` splits list, create, extract, verify, modify, and salvage; custom `memmap2` + Rayon parallel central-directory extractor, plus `.apk`/`.jar`/`.epub`/`.docx`/`.vsix` container recognition)
    - **Streaming ZIP writer (`ZipStreamWriter`)**: unencrypted archives emit Local File Headers and raw compressed payloads sequentially straight into the archive while accumulating the Central Directory in memory and writing it once in `finish` (no per-entry temp ZIPs or `raw_copy_file` copies; supports ZIP64 entry counts and archive comments). Encrypted archives keep the `ZipWriter` AES streaming path.
    - **Parallel small/medium file compression (≤ 16 MiB)**: Deflate entries are compressed with `libdeflater` (C libdeflate, AVX2/SSE optimized, thread-local reusable compressors) into raw compressed payloads. Directory entries ride along as `ZipBatchOp::Dir` without forcing mid-batch flushes; batch caps are **4,096 files / 32 MiB raw bytes**. While the Rayon pool compresses in parallel, the calling thread writes LFH + payloads in original order, overlapping parallel compression with the serial writer.
    - **Multithreaded large-file Deflate (pigz-style, ≥ 16 MiB)**: for unencrypted entries with large-file parallel mode enabled (`zip_mt_zstd`, default `true`), a file is split into **4 MiB** chunks, each compressed in parallel seeded with the preceding chunk's trailing **32 KiB** dictionary; non-final chunks end with a byte-aligned `Sync` flush and are stitched into **one standard Deflate stream** streamed directly into the target entry. Large Zstd files use **8 MiB** parallel chunks written as standard multi-frame streams directly into the entry.
    - **Parallel extraction optimizations**: after `memmap2` mapping, `prefetch_mmap_slice` issues asynchronous kernel read-ahead; entries < 64 KiB are decoded into one bounded buffer and written in a single call (skipping preallocation); parallel and streaming extraction report byte-level throttled progress.
  - `sevenz_engine.rs`: `.7z` (native C `Lzma2Encoder` multithreaded LZMA2 with `CancelToken` propagated into the C progress callback and pipe I/O so cancellation interrupts promptly; byte-level progress inside solid blocks; deduplicated directory pre-creation from headers on extract, plus buffered parallel batch writes for small files ≤ 1 MiB)
  - `tar_stream.rs`: `.tar`, `.tar.{zst,gz,xz,bz2,br,lz4}` and `.gz`/`.zst`/`.xz`/`.bz2`/`.lz4`/`.br` single-stream read/write
    - **Parallel Gzip (`ParallelGzipWriter`)**: pigz-style multithreaded Gzip with adaptive **128 KiB–1 MiB** chunks (aiming for ~3 chunks per worker); each chunk is compressed in parallel seeded with the previous chunk's trailing **32 KiB** dictionary, non-final chunks end with a byte-aligned `Sync` flush, and the result is **one standard Gzip member** (single CRC32 and ISIZE trailer written at the end).
    - **Preset levels**: `.gz` / `.tar.gz` use `fast`=3, `balanced`=6, `ultra`=9; `.zst` / `.tar.zst` use `fast`=1, `balanced`=9, `ultra`=19 (other formats 3/9/19, `custom` defaults to 6).
    - **Zstd LDM**: enabled for `fast` / `balanced` / `ultra` presets without an explicit level when input > 2 MiB; the window is the smallest power of two covering the input (`window_log` 21–27, capped at 128 MiB).
    - Extraction also uses buffered parallel batch writes for files ≤ 1 MiB.
  - `readonly_archives.rs`: `.rar` (RAR5 encrypted/solid/`.partN.rar`), `.cab`, `.lzh`/`.lha`, `.ar`, `.deb`, `.cpio`, `.rpm`
  - `readonly_images.rs` + `wim.rs`: `.iso` (UDF + ISO 9660 + Joliet), `.wim`/`.esd`/`.swm` (Raw/XPRESS/LZX/LZMS), `.dmg`, `.vhd`, `.vhdx`
  - `udf.rs`: pure-Rust **UDF (ECMA-167 / 1.02–2.60)** read-only filesystem parser (preferred for `.iso`)
  - `installer.rs` + `msi.rs` + `msi/` + `nsis_tree.rs` + `inno_tree.rs`: `.msi` exact `File`/`Component`/`Directory` install tree + native FDI CAB extraction (with generic OLE CFB / `[MSI-Contents]` fallback), `.msp`/`.mst`/`.cfb` (OLE compound documents + embedded CAB expansion), and `.exe` (7z/RAR/ZIP SFX plus NSIS / Inno Setup per-file tree reconstruction) read-only unpacking
- `batch.rs`: batch compress, batch extract, and batch convert orchestration.
- `scheduler.rs`: P/E-bound Rayon pool, 4-stage bounded lock-free pipeline, and buffered parallel small-file writes (`flush_buffered_writes`: files ≤ **1 MiB** are buffered in memory and flushed in batches of **512 files or 8 MiB** with concurrent create + preallocation + write on the thread pool).
- `smart.rs`: Smart Store (extension/magic/Shannon entropy) and solid cluster sorting (sort keys in order: directories first → type cluster → extension → **base filename without directory** → full archive path; the filename key groups similarly named files like `chunk.001` / `chunk.002` across directories).
- `security.rs`: Zip Slip / ADS / reserved names / symlink escape / Zip Bomb guards, RTLO & double-extension/script risk inspection, and privacy-mode junk-file filtering.
- `password.rs`: `OsRng` strong password generator and offline entropy/weak-password checker.
- `sm2_sign.rs`: Chinese national cryptography SM2 (GM/T 0003-2012) + SM3 keygen, signing, and verification.
- `par2.rs` + `par2/`: standard PAR2 2.0 recovery sets (slice-level Reed-Solomon `.par2` index + `.volXX+YY.par2` volumes) creation, verification and repair (`gf.rs`, `md5.rs`, `packet.rs`, `parse.rs`, `create.rs`, `verify.rs`, `repair.rs`). Recovery-block generation and repair RHS accumulation/solving can run on the D3D12 GPU path (`hyperzip_win::gf16_gpu`, requiring total size ≥ 256 MiB, ≥ 32 recovery blocks, and the work thresholds; creation is controlled by `Par2CreateOptions::use_gpu`, and failures fall back to CPU), emitting `par2-create` / `par2-repair` progress events (GPU steps carry a `(GPU)` suffix).
- `split.rs`: volume splitting and `MultiVolumeReader`.
- `encoding.rs`: `chardetng` + `encoding_rs` filename sniffing and live re-decoding.
- `hash.rs`: parallel `BLAKE3` / `SHA-256` / `CRC32` with manifest export and verification.
- `vault.rs`: DPAPI-backed local password vault.
- `config.rs`: shared `HyperConfig` (`hyperzip.json`), `Language`, `ThemeMode`, custom context-menu items (`ShellCustomItem` / `BuiltinShellItemOverride`), and portable-mode detection.
- `content_search.rs`: shared streaming in-archive full-text search helpers (text-candidate filter, bounded entry reads, line/snippet matching) used by the GUI and CLI.
- `diff.rs`: entry-level archive diff (`added` / `removed` / `modified` / `size-changed` / `identical`) and incremental patch archive creation (CLI `diff` / `patch`).
- `health.rs`: background integrity health scan (CRC32 + full-archive BLAKE3, no disk writes) plus sibling `.par2` recovery-set detection.
- `progress.rs`: throttled mid-file streaming progress (default every 100 ms) for huge single files; `CancelToken::flag()` exposes the shared cancel flag. Byte-level throttled progress also covers parallel ZIP compress/extract batches and 7z solid block reads.
- `theme.rs`: shared Material Design 3 tonal palette, scheme generation, and contrast helpers.

### `crates/hyperzip-shell` & `crates/hyperzip-cli`
- `hyperzip-shell`: pure-Rust `windows-rs` Windows 11 top-level context menu COM extension.
- `hyperzip-cli`: `hzip.exe` (`cli/` parser definitions, `commands/` subcommand handlers, `bench.rs` comparison matrix and report exporter) covering compression/extraction/listing/testing/rename/comment, batch operations, hash manifests, SM2 signing, PAR2, split volumes, the DPAPI vault, templates, archive diff/patch, read-only repacking, and `--json` NDJSON progress output. Both `hyperzip-cli` and `hyperzip-gui` set `mimalloc` as their global allocator (`#[global_allocator]`).

### `crates/hyperzip-gui` (Desktop Application)
Split into state/logic (`src/app/`) and UI (`src/ui/`):

- `src/app/` (state & logic):
  - `app/mod.rs` + `app/state.rs` + `app/launch.rs` + `app/lifecycle.rs` + `app/appearance.rs` + `app/clipboard.rs` + `app/vault.rs`: state structs, `LaunchAction` dispatch, lifecycle, appearance/material sync, clipboard, vault, and the `eframe::App::update` entry point.
  - `app/worker.rs` + `app/worker/`: background job scheduling; `worker.rs` keeps path/filter/sort helpers while `app/worker/` splits browse, extract, compress, maintenance, clipboard, search, preview, and event polling.
  - `app/queue.rs`: background batch task queue (compress/extract queuing, concurrency cap, speed limit, completion toast, auto-shutdown). Emits an initial `stage = "prepare"` progress event immediately on spawn so the scan phase has progress feedback.
  - `src/filter.rs` (exported by `lib.rs`, used by `app/mod.rs`): Everything-style fast filter (space-separated AND, `|` OR, `!`/`-` exclusion, `*`/`?` wildcards, quoted phrases, `ext:`, `file:`/`folder:`, `size:`/`pisize:`, `dm:`/`dc:`/`da:`, `path:`, and regex mode).
  - `app/helpers.rs`: path deduplication, Explorer reveal, and byte formatting.
- `src/ui/` (UI layer):
  - `ui/mod.rs` + `main_window.rs` (`main_window/` submodules) / `toolbar.rs` / `panels.rs` / `adv_search.rs` / `batch_convert.rs` / `browser_actions.rs`: main window layout, toolbar, status panels, advanced search, batch convert, and browser interaction methods.
  - `ui/dialogs.rs` + `ui/dialogs/`: modal dialog module root and per-domain submodules (core modals, compress, hash, recovery, vault, settings + `settings/` submodules, password, operation dialogs, and shell integration); the compress dialog's password input row adapts to available width (generator buttons wrap on narrow widths) and draws the show/hide eye inline with hover highlighting.
  - `ui/quick_task.rs`: compact progress window for Explorer quick tasks.
  - `ui/table.rs`: O(1) virtual scrolling table for 1M+ entries (live keyword/regex filtering plus a 1M-entry stress entry).
  - `ui/preview.rs` + `ui/preview/`: lightweight in-memory previewer (`syntect` highlighting, JSON, Markdown, images, Hex).
  - `ui/queue_panel.rs`: batch queue panel (progress, cancel, reorder, concurrency settings). Running tasks always show a progress bar plus a detail line with percent, processed/total bytes, speed, current item, and elapsed time (`mm:ss`); cancel/remove actions are deferred until after list rendering completes.
  - `ui/fonts.rs`: system CJK and UI font loading.
  - `ui/i18n.rs` + `ui/i18n/`: zero-dependency strongly typed `Msg` enum and dispatcher, with per-language dictionaries in `zh_cn.rs`, `en_us.rs`, and `ja_jp.rs`.
  - `ui/theme.rs` + `ui/theme/`: Material 3 design tokens (light/dark surfaces, radii, spacing), 9 legacy-compatible accent seeds, and Mica / Mica Alt / Acrylic window materials (see [`themes.md`](../user-guide/themes.md)).

---

## 3. Four-Stage Bounded Pipeline & Hardware Scheduling

`scheduler.rs` connects stages with a bounded `crossbeam-channel` (capacity **64**) to cap peak memory:

```mermaid
flowchart LR
    S1["1. Producer<br/>Zero-copy read / task dispatch"] --> S2["2-3. Hybrid Rayon Pool<br/>Parallel decode + SIMD hash"]
    S2 --> S4["4. Preallocated Writer<br/>NTFS SetEndOfFile sequential write"]
```

- **SIMD**: auto-selects `AVX-512` / `AVX2` / `SSE4.2` / `AES-NI` / `PCLMULQDQ` / `NEON`.
- **P/E core binding**: binds Rayon worker threads via `CoreMode` (`all` / `p-only` / `e-only`).
- **Compile-time & allocator tuning**: the release profile uses `lto = "fat"` + `codegen-units = 1` + `panic = "abort"`; GUI and CLI use the `mimalloc` global allocator to reduce multi-threaded small-allocation overhead.

---

## 4. Security Guards

`crates/hyperzip-core/src/security.rs` implements three layers:

1. **Path & link validation (`sanitize_archive_path` / `validate_symlink_target`)**
   - Blocks empty paths, NUL/control chars, leading `/` and UNC paths, Windows drive prefixes (`C:/`), and `..` traversal.
   - Blocks NTFS alternate data streams (`:`) and Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`).
   - Limits directory nesting depth (default `64`) and simulates link resolution to prevent escaping the target root.
2. **Streaming Zip Bomb guard (`ZipBombGuard`)**
   - Enforces the single-file cap (default `20 GiB`), total extracted cap (default `50 GiB`), and entry count cap (default `2,000,000`).
   - After `10 MiB` has been extracted, the compression ratio is checked live (default cutoff `100.0x`) and aborts immediately when exceeded.
3. **Provenance, AV & privacy** (see [`security-privacy.md`](../user-guide/security-privacy.md))
   - MotW `:Zone.Identifier` ADS propagation (written in parallel across extracted files via Rayon) keeps SmartScreen and Office Protected View effective.
   - RTLO bidi control characters (`U+202E`, ...) are escaped and highlighted, hard-blocked by default (`block_rtlo_names = true`), and double extensions / dangerous scripts trigger confirmation dialogs.
   - Optional Windows Defender (`MpCmdRun.exe`) pre-extract scanning and AMSI in-memory streaming scans (with a process-wide cached AMSI context).
   - Privacy packing (filter OS junk + strip timestamps/ACL/UID/GID) and Windows Hello vault gating.

---

## 5. Explorer Multi-Select Batch Coalescing

When a user selects multiple files and triggers a static registry context-menu verb, Explorer launches one `HyperZip.exe` process per item. `crates/hyperzip-win/src/shell_batch.rs` merges them into a single job:

1. Acquire a per-action named mutex (`Local\HyperZip_ShellBatch_<action>`).
2. The first process becomes the **Leader**, creates a queue file, and opens a **650 ms** sliding quiet window (max wait 6000 ms).
3. Later processes become **Followers**, append their paths, and exit silently.
4. When the window closes, the Leader reads all de-duplicated paths, deletes the queue file, and performs one compression.
5. When called from the Windows 11 `hyperzip_shell.dll` COM extension (which already receives all selected items via `IShellItemArray`), the wait window is skipped.
