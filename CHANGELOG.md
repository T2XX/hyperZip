# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.2] - 2026-12-25

### Added

- Direct3D 12 compute-shader acceleration for PAR2 recovery-block generation and repair (GF(2^16) slice accumulation, two ping-pong GPU slots, 4-bit split-table coefficients in shared memory). It engages automatically above the workload thresholds (total input ≥ 256 MiB, ≥ 32 recovery blocks, sufficient slice × block work), falls back to the CPU path when D3D12 is unavailable or a GPU step fails, and can be disabled with `hzip par2 create --no-gpu`. PAR2 create/repair now also emit progress events (`par2-create` / `par2-repair`, GPU steps suffixed with `(GPU)`).
- Multithreaded pigz-style Deflate for unencrypted ZIP entries ≥ 16 MiB (4 MiB chunks with 32 KiB dictionary carry-over stitched into one standard Deflate stream, gated by the large-file parallel option `--no-zip-parallel` / GUI checkbox).
- Multithreaded pigz-style Gzip writer for `.gz` / `.tar.gz` (adaptive 128 KiB–1 MiB chunks compressed in parallel with 32 KiB dictionary carry-over and `Sync` flushes, emitted as a single standard Gzip member).
- Zstd long-distance matching (LDM) for `.zst` / `.tar.zst` in `fast`, `balanced`, and `ultra` presets when no custom compression level is specified; the window adapts to the input size (smallest power of two covering the input, `window_log` 21–27, capped at 128 MiB) and LDM only engages above 2 MiB of input.

### Changed

- Release profile switched from `lto = "thin"` to `lto = "fat"`, and both the GUI and CLI now use `mimalloc` as their global allocator.
- ZIP compression speedup: unencrypted archives are written through a lightweight streaming writer that emits Local File Headers and raw compressed payloads straight into the archive and accumulates the Central Directory in memory (no per-entry temp ZIPs or `raw_copy_file` copies). Small/medium Deflate files (≤ 16 MiB) use `libdeflate` on the Rayon pool (batch limits 4,096 files / 32 MiB, directory entries batched inline); large Deflate (pigz-style stitched stream) and Zstd (8 MiB multi-frame) entries stream chunk-parallel directly into the entry. `--no-zip-parallel` also disables pigz-style MT Deflate. Encrypted archives keep the `ZipWriter` AES streaming path.
- `.gz` / `.tar.gz` preset levels are now distinct: `fast` = 3, `balanced` = 6, `ultra` = 9 (previously both `balanced` and `ultra` clamped to 9); `.zst` / `.tar.zst` `fast` uses level 1 (with LDM) for speed.
- Faster extraction: ZIP parallel extraction decodes entries < 64 KiB into one bounded buffer for a single write, kicks off async mmap read-ahead (`prefetch_mmap_slice`), and reports byte-level progress while decompressing; `.7z` and `.tar.*` use deduplicated directory pre-creation plus buffered parallel batch writes for files ≤ 1 MiB; `FILE_FLAG_SEQUENTIAL_SCAN` read hints, parallel MotW ADS writes, and a process-wide cached AMSI module/context.
- 7z LZMA2 compression now propagates `CancelToken` into the C encoder progress callback and pipe I/O for prompt cancellation, and reports byte-level progress inside solid blocks; ZIP parallel/streaming compression and extraction also report byte-level progress.
- Solid archive sorting now orders by cluster group → extension → base filename → full path so same-series filenames group across directories.
- GUI polish: task queue items immediately show a progress bar and detailed live metrics (`percent`, bytes, speed, current item, elapsed time) with deferred cancel/remove mutations, the status-bar speed readout uses a fixed-width slot to prevent layout jitter, the password input / generator button row adapts to narrow widths (eye toggle drawn inline), and the ZIP parallel toggle tooltip explains the Deflate/Zstd thresholds and compatibility behavior.

## [2.0.1] - 2026-12-25

### Added

- Native multithreaded LZMA2 compression for `.7z` via a bundled LZMA SDK 26.00 FFI crate (`hyperzip-lzma2-sys`) and a patched `sevenz-rust2` fork, with preset-tuned dictionaries and streaming solid blocks up to 256 MiB.
- Benchmark comparison guide (English / Simplified Chinese) with measured results against 7-Zip 26.00, Windows bsdtar, and PowerShell, plus the `scripts/benchmarks.mjs` host runner.
- `hzip bench` now runs a format/level compression-ratio and speed comparison matrix alongside the original engine micro-benchmarks, with `--formats`, `--presets`, `--levels`, `--input`, `--rounds`, `--skip-extract`, and repeatable `--report` export to Markdown, CSV, standalone HTML, and JSON.

### Fixed

- Built-in shell menu settings: added localized labels for the four newer verbs (`extract-each`, `add-each-zip`, `convert-7z`, `convert-tar-zst`) and right-aligned the second-level group dropdowns.
- ZIP presets now consistently use Deflate (fast level 1, balanced 6, ultra 9) instead of Zstd for broad extractor compatibility, and `hzip bench` codec labels match the actual encoder.
- Windows Explorer quick task window opened oversized with large empty areas.
- Entry table rubber-band selection now auto-scrolls near the top/bottom edges, and wheel scrolling during a drag no longer drops the anchored selection.

## [2.0.0]

Initial public release: native core engine, desktop GUI, `hzip` CLI, and the Windows 11 shell extension.

### Added

- **Core engine** (`hyperzip-core`): read/write support across 30 archive and image formats, zero-temp-file streaming for compound `.tar.*` (including `.tar.br`), single-stream `.lz4` / `.br`, read-only extraction for `.iso` (UDF ECMA-167 / ISO 9660 / Joliet), `.msi`, and `.exe` SFX / NSIS / Inno installers.
- **Smart engine**: Smart Store / Smart Extract policies and cross-platform filename encoding detection.
- **Security shield**: Zip Slip, zip bomb, symlink escape, RTLO/bidi, and double-extension blocking by default; Mark of the Web (`:Zone.Identifier`) inheritance; Windows Defender / AMSI scanning; privacy-mode packing.
- **Recovery & integrity**: damaged archive salvage, split-volume direct read, parallel hashing (`BLAKE3` / `SHA-256` / `CRC32`), standard PAR2 recovery sets (create / verify / repair), and background integrity health checks.
- **Shared workflows**: in-archive add/delete for ZIP / 7z / TAR families, extract conflict policies, hash manifest dialog, archive diff and incremental patch generation, and a background task queue with concurrency cap, speed limit, completion toast, and auto-shutdown.
- **Desktop app** (`hyperzip-gui`): egui/eframe native GUI with no WebView, virtual scrolling for 1M+ entries, Everything-style live filtering, streaming in-archive full-text search, in-memory preview (code / JSON / Markdown / image / Hex), `CF_HDROP` clipboard paste and copy, virtual drag-out, `ITaskbarList3` taskbar progress, and no-console quick task windows.
- **CLI** (`hyperzip-cli`): `hzip.exe` with `ouch`-style aliases (`a` / `x` / `l` / `t` / `d`), NDJSON progress and JSON output, hashing, recovery records, and vault commands.
- **Windows 11 integration** (`hyperzip-shell`): `IExplorerCommand` top-level context menu COM DLL with per-user registration (no admin required) and multi-select batch coalescing.
- **Theming & localization**: 9 preset accent seeds, Mica / Mica Alt / Acrylic materials, `ui_scale` (75%–175%), and built-in Simplified Chinese / English / Japanese UI.
- **Performance**: runtime SIMD detection (`AVX2` / `AES-NI` / `PCLMULQDQ`), hybrid P/E-core thread pinning (all / P-only / E-only background mode), NTFS `SetEndOfFile` preallocation, static CRT linking, and single-file portable execution.
- **Documentation & release**: bilingual docs (`docs/en-us/`, `docs/zh-cn/`), WiX MSI and Winget manifest templates, fuzzing targets, and the portable `win-x64` release workflow.

[Unreleased]: https://github.com/ns2250225/hyperZip/compare/v2.0.2...HEAD
[2.0.2]: https://github.com/ns2250225/hyperZip/releases/tag/v2.0.2
[2.0.1]: https://github.com/ns2250225/hyperZip/releases/tag/v2.0.1
[2.0.0]: https://github.com/ns2250225/hyperZip/releases/tag/v2.0.0
