# Security & Privacy

Overview of **HyperZip** security and privacy features: download provenance, spoofed filename detection, privacy packing, Windows Hello vault gating, and password generation.

---

## 1. Pre-Extraction Security Checks

### 1.1 MotW (Mark of the Web) Propagation

Archives downloaded by a browser carry the NTFS alternate data stream `:Zone.Identifier` (usually containing `ZoneId=3`). If an archiver drops this marker, Windows SmartScreen and Office Protected View can be bypassed.

- **Default behavior**: `propagate_motw` is `true`. On extraction HyperZip reads the source archive's `:Zone.Identifier` and writes it to every extracted file (ADS writes run concurrently via Rayon, reducing overhead on archives with many small files).
- **Graceful fallback**: skipped on FAT32 / exFAT volumes that do not support NTFS ADS, without interrupting extraction.
- **Reporting**: when the source archive came from the Internet (`ZoneId=3`) or a restricted site (`ZoneId=4`), the extraction report's `warnings` record how many files inherited the marker.
- **CLI control**: opt out with `hzip x archive.zip --no-motw`.

### 1.2 RTLO Spoofing, Double Extensions & Dangerous Scripts

While listing and previewing entries, `inspect_entry_risk` classifies:

| Risk | Type | Typical example | Handling |
| :--- | :--- | :--- | :--- |
| **Critical** | RTLO bidi override spoofing | `invoice\u{202E}gpj.exe` (renders as `invoiceexe.jpg`) | Red highlight in the list plus escaped display `[U+202E]`; `block_rtlo_names` defaults to `true` and hard-blocks extraction (disable with `--no-block-rtlo`) |
| **Critical** | Double extension | `salary.pdf.exe`, `report.docx.scr` | Red highlight plus hover risk hint |
| **Critical** | Shortcuts / shell links | `.lnk`, `.pif`, `.url`, `.scf` | Red highlight plus high-risk confirmation dialog on open |
| **Warning** | Executables / installers | `.exe`, `.scr`, `.msi`, `.dll`, `.cpl`, `.jar` | Amber highlight plus high-risk confirmation dialog on open |
| **Warning** | High-risk scripts | `.ps1`, `.vbs`, `.vbe`, `.js`, `.bat`, `.cmd`, `.hta`, `.reg` | Amber highlight plus high-risk confirmation dialog on open |

> Detected bidirectional control characters: `U+202A`–`U+202E`, `U+2066`–`U+2069`, `U+200E`, `U+200F`, `U+061C`.

### 1.3 Windows Defender & AMSI Integration

HyperZip loads Windows anti-malware capabilities dynamically at runtime (`LoadLibraryW`); there is no hard compile-time or runtime dependency:

- **Windows Defender pre-extract scan (`defender_scan_before_extract` / `--defender-scan`)**
  - Locates `%ProgramFiles%\Windows Defender\MpCmdRun.exe` (plus the newest platform directory under `ProgramData\Microsoft\Windows Defender\Platform`).
  - Runs `MpCmdRun.exe -Scan -ScanType 3 -File <archive> -DisableRemediation`; on a threat it only reports and aborts extraction and never silently deletes the source archive.
- **Windows AMSI in-memory scan (`amsi_scan_enabled` / `--amsi-scan`)**
  - Loads `amsi.dll` dynamically; the module handle, exported function table, and `AmsiInitialize` context are initialized once per process and cached, opening/closing only an independent session per scan and calling `AmsiScanBuffer` — avoiding repeated DLL load and context init overhead per file.
  - Scans extracted file buffers up to 16 MiB. On detection the extracted file is deleted immediately and a `ThreatDetected` error is returned.

---

## 2. Privacy Protection

### 2.1 Privacy / Clean Mode Packing

Use **Privacy Mode** (the compress dialog checkbox, or `--privacy` on the CLI) when sharing archives:

- **Automatic OS junk filtering**:
  - `.DS_Store`, `Thumbs.db`, `desktop.ini`, `ehthumbs.db`, `ehthumbs_vista.db`, `Icon\r`
  - macOS resource forks `._*` and `__MACOSX/` directories
- **Timestamp and permission metadata stripping**:
  - **ZIP**: modification time reset to the DOS epoch, permissions normalized to `0o644` / `0o755`.
  - **TAR / `.tar.*`**: `mtime=0`, `uid=0`, `gid=0`, empty `username`/`groupname`, permissions normalized to `0o644` / `0o755`.
  - **7z**: `last_modified_date`, `creation_date`, `access_date`, and `windows_attributes` removed.

### 2.2 In-Memory Preview

The built-in previewer decrypts and reads entry content in memory through `HyperEngine::read_entry_bytes`, so no plaintext temp file is written to `%TEMP%`.

### 2.3 Delete Sources After Compression

When **Delete source files after completion** is checked (`delete_sources_after_compress` / `--delete-sources`), source files and folders are plainly deleted after a successful pack — no multi-pass overwrite, and no recycle-bin recovery. Use with care.

---

## 3. Password Vault & Strong Password Generator

### 3.1 Windows Hello Biometric / PIN Vault Unlock

On top of local DPAPI binding, **`require_windows_hello_for_vault`** adds a second gate:

- Calls native `credui.dll` (`CredUIPromptForWindowsCredentialsW`) to show the fingerprint, face, or PIN prompt;
- When enabled, the vault starts locked on every launch; saved entries are not loaded or shown before verification succeeds;
- A locked vault is never auto-tried (GUI and CLI); CLI `hzip vault` and `pw gen --save-label` also verify Windows Hello first;
- Unchecking the option to disable Windows Hello protection also requires a successful verification, so the lock cannot be bypassed;
- The returned credential buffer is zeroed and freed immediately after use.

### 3.2 Strength Meter & Password Generator

- **Live evaluation (`evaluate_password_strength`)**: offline entropy (bits), character-set diversity, and a 0–100 score (very weak / weak / fair / strong / very strong), plus a built-in common/leaked password dictionary and repeated (`aaa`) / sequential (`abcd`, `1234`) pattern checks.
- **High-entropy generation (`generate_strong_password`)**: OS CSPRNG (`OsRng`) with rejection sampling (no modulo bias), returned as `Zeroizing<String>`, excluding ambiguous characters (`O`/`0`/`I`/`l`/`1`) by default.
- **GUI experience**: the compress dialog offers a strength bar, risk hints, one-click generation (copied to the clipboard), and a "save to vault" option.

---

## 4. Related `hyperzip.json` Fields

| Field | Struct | Default | Description |
| :--- | :--- | :--- | :--- |
| `security.propagate_motw` | `SecurityPolicy` | `true` | Propagate `:Zone.Identifier` on extract |
| `security.warn_dangerous_extensions` | `SecurityPolicy` | `true` | Dangerous-extension warnings (RTLO, double extensions, executables/scripts/shortcuts); disabling keeps only RTLO spoofing detection |
| `security.only_show_critical_risks` | `SecurityPolicy` | `false` | Show only critical risks (hide warning-level entries such as executables/scripts) |
| `security.block_rtlo_names` | `SecurityPolicy` | `true` | Block RTLO filenames during extraction (configurable, or `--no-block-rtlo`) |
| `security.amsi_scan_enabled` | `SecurityPolicy` | `false` | Enable Windows AMSI buffer scanning |
| `security.defender_scan_before_extract` | `SecurityPolicy` | `false` | Scan archive with Defender (`MpCmdRun.exe`) before extraction |
| `security.skip_defender_protection` | `SecurityPolicy` | `false` | Bypass custom Defender scan (`--no-defender`) |
| `security.max_compression_ratio` | `SecurityPolicy` | `100.0` | Zip Bomb compression-ratio cutoff |
| `security.ratio_check_min_bytes` | `SecurityPolicy` | `10 MiB` | Minimum extracted bytes before ratio check |
| `security.max_total_extracted_bytes` | `SecurityPolicy` | `50 GiB` | Max total extracted bytes |
| `security.max_single_file_bytes` | `SecurityPolicy` | `20 GiB` | Max single extracted file size |
| `security.max_entry_count` | `SecurityPolicy` | `2,000,000` | Max archive entries |
| `security.max_nesting_depth` | `SecurityPolicy` | `64` | Max directory depth |
| `security.block_symlink_escape` | `SecurityPolicy` | `true` | Block symlinks/hardlinks escaping target dir |
| `security.block_ntfs_ads` | `SecurityPolicy` | `true` | Block NTFS alternate data streams (`file.txt:hidden`) |
| `security.trusted_archives` | `SecurityPolicy` | `[]` | Explicitly trusted archive paths (skip the high-risk confirmation prompt in-session) |
| `require_windows_hello_for_vault` | `HyperConfig` | `false` | Require Windows Hello for vault access |
| `auto_try_vault` | `HyperConfig` | `true` | Auto-try DPAPI vault on encrypted archives (when Hello protection is enabled, only after unlock) |
| `delete_archive_after_extract` | `HyperConfig` | `false` | Automatically delete the source archive after extraction |
| `ui_scale` | `HyperConfig` | `1.0` | UI scale (`0.75`–`1.75`) |
| `color_mode` | `HyperConfig` | `"auto"` | Appearance mode (`"auto"` / `"light"` / `"dark"`) |
| `language` | `HyperConfig` | `zh-cn` | Active UI language (`zh-cn` / `en-us` / `ja-jp`, built in; no external locale-pack imports) |
| `shell_custom_items` | `HyperConfig` | `[]` | User-defined Explorer context menu items |
| `shell_builtin_overrides` | `HyperConfig` | `[]` | Enabled state, order, and submenu group overrides for built-in context menu verbs |
