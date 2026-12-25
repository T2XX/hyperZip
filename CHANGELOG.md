# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `hzip bench` now runs a format/level compression-ratio and speed comparison matrix alongside the original engine micro-benchmarks, with `--formats`, `--presets`, `--levels`, `--input`, `--rounds`, `--skip-extract`, and repeatable `--report` export to Markdown, CSV, standalone HTML, and JSON.

### Fixed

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

[Unreleased]: https://github.com/ns2250225/hyperZip/compare/v2.0.0...HEAD
[2.0.0]: https://github.com/ns2250225/hyperZip/releases/tag/v2.0.0
