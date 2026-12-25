<div align="center">

<img src="assets/hyperzip.png" alt="HyperZip Logo" width="128" height="128" />

# HyperZip

**High-performance native multi-format archiver for Windows 10/11, written in Rust**

*Single-file portable binary · Zero console flash · Hybrid P/E-core scheduling · 30 archive & image formats*

<p>
  <a href="https://github.com/ns2250225/hyperZip/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/ns2250225/hyperZip/release.yml?style=flat-square&label=build" alt="Build Status" /></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square&logo=windows" alt="Platform" />
  <img src="https://img.shields.io/badge/Language-Rust%202021-DEA584?style=flat-square&logo=rust" alt="Language" />
  <img src="https://img.shields.io/badge/Formats-30%20Supported-2EA44F?style=flat-square" alt="Formats" />
  <img src="https://img.shields.io/badge/License-MITNC--1.1-orange?style=flat-square" alt="License" />
</p>

<p>
  <b>English</b> | <a href="./README.zh-CN.md">简体中文</a>
</p>

</div>

---

## Overview

**HyperZip** is a native Windows archive manager built with Rust (with `.rar` read-only extraction provided by `libunrar`). The GUI, the `hzip` CLI, and the Win11 shell extension share `hyperzip-core`, `hyperzip-win`, the `hyperzip.json` config file, and the DPAPI-encrypted password vault (`vault.dpapi.json`).

| Component | Binary | Description |
| :--- | :--- | :--- |
| **Desktop app** | `HyperZip.exe` | Standalone egui/eframe native GUI, zero WebView dependency, static CRT linking, single-file portable execution |
| **CLI** | `hzip.exe` | Script-friendly command-line tool with NDJSON structured progress output |
| **Win11 Shell Extension** | `hyperzip_shell.dll` | Native `IExplorerCommand` top-level context menu COM DLL that automatically launches the registered `HyperZip.exe` |

---

## Features

- **Hardware-Aware Performance**: Runtime SIMD detection (`AVX2` / `AES-NI` / `PCLMULQDQ`), Windows hybrid P/E-core thread pinning (All / P-cores / E-cores background mode), NTFS `SetEndOfFile` preallocation and sequential-read cache hints; parallel libdeflate ZIP compression streamed straight into the archive, pigz-style multithreaded Deflate for large files, parallel Gzip for `.gz` / `.tar.gz`, adaptive-window LDM for `.zst` / `.tar.zst`, buffered parallel small-file extraction for `.7z` / `.tar.*`, `mimalloc` allocator, and fat-LTO release builds.
- **30 Formats & Smart Engine**: Full read/write for mainstream archives, zero-temp-file streaming for `.tar.*` (including `.tar.br`), `.lz4`/`.br` single-stream read/write, read-only extraction for `.iso` (UDF ECMA-167 / ISO 9660 / Joliet) and `.msi` / `.exe` SFX / NSIS / Inno installers, Smart Store / Smart Extract, and automatic filename encoding detection.
- **Security, Privacy & Recovery**: Default protection against Zip Slip, Zip Bombs, symlink escapes, RTLO/bidi overrides, and double extensions; Mark of the Web (`:Zone.Identifier`) inheritance; Windows Defender / AMSI scanning; privacy packing; Windows Hello vault unlock; damaged archive salvage; split-volume direct read; and parallel hashing (`BLAKE3` / `SHA-256` / `CRC32`).
- **Shared Workflows**: in-archive add/delete (ZIP / 7z / TAR family), extract conflict policies (ask / overwrite / skip / auto-rename), hash & checksum manifest dialog, background task queue (concurrency cap, speed limit, completion toast, auto-shutdown), standard **PAR2 recovery sets** (create / verify / repair with automatic D3D12 GPU acceleration for large workloads, also available from the CLI), automatic background Integrity Health after opening an archive, and archive diff / incremental patch generation.
- **Native Windows Experience**: Virtual scrolling for 1M+ entries, Everything-style live filtering, streaming in-archive full-text search (bounded per-entry reads, cancelable, hit preview), in-memory preview (`Space` / double-click with code/JSON/Markdown/image/Hex), `CF_HDROP` clipboard paste & copy (`Ctrl+V` files into the compress dialog and copy selected entries into Explorer), virtual drag-out streams (drag any selected list row to Explorer/Desktop, or hold the drag-out button), `ITaskbarList3` taskbar progress, and compact no-console quick task windows.
- **Themes & Localization**: 9 preset accent seeds (config-compatible), Mica / Mica Alt / Acrylic window materials, opacity/radius/density tuning, accent color derived from a single `#RRGGBB` seed, `ui_scale` (`75%`–`175%`, `Ctrl +/-/0`), and a `language` config with Simplified Chinese / English / Japanese built in (no external locale packs or runtime imports).

---

## Installation

### Requirements

- Windows 10 (21H2+) or Windows 11, `x86_64`
- No runtime, WebView2, or installer required — the portable build is a single zip

### Portable package

1. Download `HyperZip-win-x64.zip` from the [latest release](https://github.com/ns2250225/hyperZip/releases).
2. Extract it anywhere (for example `D:\Tools\HyperZip`).
3. Run `HyperZip.exe` for the GUI, or `hzip.exe` from a terminal.

The extracted folder contains `HyperZip.exe`, `hzip.exe`, `hyperzip_shell.dll`, and `portable.flag`.

---

## Usage

### Desktop app

Launch `HyperZip.exe`, then drag archives or folders onto the window. Filter with the search box, preview any entry with `Space` or a double-click, and use the task queue for long-running jobs.

### CLI examples

```powershell
# Inspect hardware acceleration and supported formats
hzip info

# Fast compression on E-cores & Smart Extract
hzip a backup.zip ./src --preset fast --core-mode e-only
hzip x backup.zip -o ./out --smart
```

See the [`hzip` CLI reference](./docs/en-us/user-guide/cli-guide.md) for every subcommand and flag.

### Explorer context menu

Register or unregister the top-level context menu items (no administrator rights required):

```powershell
.\HyperZip.exe --register-shell
.\HyperZip.exe --unregister-shell
```

### Portable mode

Place an empty `portable.flag` (or `hyperzip.portable` / `hyperzip.json`) beside `HyperZip.exe`, pass `--portable`, or set `HYPERZIP_PORTABLE=1`. Configuration and the password vault are then stored next to the executables instead of `%APPDATA%`.

---

## Building from Source

```powershell
cargo test --workspace
cargo run -p hyperzip-gui --bin hyperzip
cargo build --release --workspace
```

Toolchain requirements, packaging steps, and the release pipeline are documented in [Build & Release](./docs/en-us/developer-guide/building-and-release.md).

---

## Documentation

- [English documentation index](./docs/en-us/README.md)
- [简体中文文档索引](./docs/zh-cn/README.md)

### User guide

| Guide | Audience | Summary |
| :--- | :--- | :--- |
| [**Security & Privacy**](./docs/en-us/user-guide/security-privacy.md) | All users | MotW, RTLO/double-extension blocking, Defender/AMSI, privacy packing, Windows Hello |
| [**Supported Formats & Smart Engine**](./docs/en-us/user-guide/formats.md) | All users | 30 formats, Smart Store/Extract, encoding detection, split volumes, recovery, roadmap |
| [**`hzip` CLI Reference**](./docs/en-us/user-guide/cli-guide.md) | CLI users / Ops | All `hzip.exe` subcommands, flags, hashing, recovery, vault, scripting |
| [**Benchmark Comparisons**](./docs/en-us/user-guide/benchmarks.md) | All users | Measured comparisons vs 7-Zip 26.00, Bandizip 8.03, official zstd 1.5.7, pigz 2.8, and WinRAR 7.30 |
| [**Themes & Appearance**](./docs/en-us/user-guide/themes.md) | Users | 9 preset accent seeds, Windows native materials, tuning sliders, accent color derivation |

### Developer guide

| Guide | Audience | Summary |
| :--- | :--- | :--- |
| [**System Architecture**](./docs/en-us/developer-guide/architecture.md) | Contributors | Workspace layout, module boundaries, lock-free pipeline, security thresholds, Explorer coalescing |
| [**Build & Release**](./docs/en-us/developer-guide/building-and-release.md) | Contributors / Maintainers | Local builds, portable packaging, MSI/Winget templates, GitHub Actions release workflow |
| [**UI Translation Guide**](./docs/en-us/developer-guide/i18n-locales.md) | Translators | Built-in languages (`ui/i18n.rs`) and translation conventions |

---

## Benchmarks

> Environment: Windows 11 x64, 12-core hybrid CPU (8P + 4E), `AVX2 + AES-NI + PCLMULQDQ`

| Metric | Result |
| :--- | :--- |
| Standalone GUI binary (`HyperZip.exe`) | **14.88 MB** (static CRT, zero external DLLs, `WINDOWS_GUI` subsystem) |
| CLI (`hzip.exe`) / Shell DLL | **7.84 MB** / **0.38 MB** |
| 4,000 × 4 KB small files → `.tar.zst` streaming | **149 ms** (16.71 MB → 26.15 KB) |
| 32 MB parallel hash throughput (`BLAKE3 + SHA-256 + CRC32`) | **1,502.5 MB/s** |

---

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](./CONTRIBUTING.md) for the toolchain, test commands, CI/CD pipeline, and commit conventions before opening a pull request.

## Security

Please report vulnerabilities privately instead of opening a public issue — see [SECURITY.md](./SECURITY.md).

## Changelog

Release history is tracked in [CHANGELOG.md](./CHANGELOG.md).

## License

Source-available under the [MIT + No Capture License (MITNC-1.1)](./LICENSE) (`LicenseRef-MITNC-1.1`). Note: this is a source-available license, not an OSI-approved open-source license.

Third-party components bundled with HyperZip (including RARLAB's `libunrar`, used strictly for read-only `.rar` extraction) remain under their respective licenses — see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md).
