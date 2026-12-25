# HyperZip Documentation (English)

**English** | [简体中文](../zh-cn/README.md) · [All languages](../README.md)

## User Guide

For people who use HyperZip as an application.

| Document | Audience | Summary |
| :--- | :--- | :--- |
| [**Supported Formats & Smart Engine**](./user-guide/formats.md) | All users | 30 archive/image formats, Smart Store/Extract, encoding detection, multi-volume reading, fault recovery, and roadmap |
| [**Security & Privacy**](./user-guide/security-privacy.md) | All users / Security-sensitive workflows | MotW propagation, RTLO/double-extension blocking, Defender/AMSI, privacy packing, Windows Hello vault, and password generation |
| [**`hzip` CLI Reference**](./user-guide/cli-guide.md) | CLI users / Automation | All `hzip.exe` subcommands, options, hashing, recovery records, vault, and scripting usage |
| [**Benchmark Comparisons**](./user-guide/benchmarks.md) | All users | Measured comparisons against 7-Zip 26.00, Bandizip 8.03, official zstd 1.5.7, pigz 2.8, and WinRAR 7.30 across `.zip`/`.7z`/`.tar.zst`/`.tar.gz` |
| [**Themes & Appearance**](./user-guide/themes.md) | All users | 9 preset accent seeds, Windows native materials, background tints, and tuning options |

## Developer Guide

For people who build, package, or extend HyperZip.

| Document | Audience | Summary |
| :--- | :--- | :--- |
| [**System Architecture**](./developer-guide/architecture.md) | Developers / Contributors | Workspace layout, module responsibilities, lock-free pipeline, security thresholds, and Explorer batch coalescing |
| [**Build & Release**](./developer-guide/building-and-release.md) | Developers / Maintainers | Local builds, portable packaging, MSI/Winget templates, and the GitHub Actions release workflow |
| [**UI Translation Guide**](./developer-guide/i18n-locales.md) | Translators / Contributors | Built-in Simplified Chinese / English / Japanese and translation conventions |

Project-wide policies live at the repository root: [CONTRIBUTING](../../CONTRIBUTING.md) · [SECURITY](../../SECURITY.md) · [CHANGELOG](../../CHANGELOG.md).

> Maintenance note: keep `zh-cn/` and `en-us/` docs in one-to-one sync. When CLI flags, defaults, or behavior change, update `user-guide/cli-guide.md` in both languages. Release pipeline changes must be reflected in `developer-guide/building-and-release.md`. Examples assume Windows PowerShell.
