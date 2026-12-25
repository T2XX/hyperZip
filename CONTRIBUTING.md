<div align="center">

# Contributing to HyperZip

<b>English</b> | <a href="./CONTRIBUTING.zh-CN.md">简体中文</a>

</div>

Thanks for your interest in **HyperZip**! This guide covers the local toolchain, code conventions, the CI/CD pipeline, and the pull request process.

---

## 1. Toolchain Requirements

- **OS**: Windows 10 (21H2+) or Windows 11 (`x64`)
- **Rust**: `rustup` + `stable-x86_64-pc-windows-msvc`
  ```powershell
  # Install Rustup via winget if it is not available yet
  winget install --id Rustlang.Rustup -e
  ```
- **C++ Build Tools & SDK**: Visual Studio C++ Build Tools (including `MSVC` and `rc.exe` from the Windows SDK, used to embed the icon and the high-DPI manifest)
- **Mirror & linker flags**: the repository-level [.cargo/config.toml](.cargo/config.toml) already configures the `rsproxy.cn` sparse index and the Windows static CRT (`+crt-static`) link flags.

---

## 2. Common Commands

```powershell
# 1. Fast compile check for the entire workspace
cargo check --workspace

# 2. Run all unit, integration, and security tests
cargo test --workspace

# 3. Launch the desktop GUI in development mode
cargo run -p hyperzip-gui --bin hyperzip

# 4. Build every release artifact (hyperzip.exe / hzip.exe / hyperzip_shell.dll)
cargo build --release --workspace

# 5. Run Criterion micro-benchmarks
cargo bench -p hyperzip-core

# 6. (Optional) Regenerate icons from assets/hyperzip.svg
cargo run --release -p hyperzip-gui --example gen_icon
```

### Fuzzing

`fuzz/` is excluded from the main workspace. Install `cargo-fuzz` and the nightly toolchain first:

```powershell
rustup toolchain install nightly
cargo install cargo-fuzz
cargo +nightly fuzz run fuzz_parsers --manifest-path fuzz/Cargo.toml
```

---

## 3. Code Organization & Design Rules

- **Layer boundaries**:
  - `crates/hyperzip-win`: Windows native API wrappers only (SIMD / P-E core scheduling, DPAPI, NTFS preallocation, `ITaskbarList3`, `CF_HDROP` clipboard, virtual drag-out, DWM accent color, MotW, AMSI/Defender, Windows Hello, shell registration and batch coalescing).
  - `crates/hyperzip-core`: compression/extraction engine, format backends, security shield, fault recovery, hashing, password strength checks, encoding detection, and shared config. No GUI dependency is allowed here.
  - `crates/hyperzip-shell`: the Windows 11 `IExplorerCommand` COM DLL — keep it lightweight.
  - `crates/hyperzip-cli`: the `hzip.exe` command-line tool.
  - `crates/hyperzip-gui`: the `hyperzip.exe` desktop app. Logic lives in `src/app/` (`mod.rs`, `state.rs`, `launch.rs`, `lifecycle.rs`, `appearance.rs`, `clipboard.rs`, `vault.rs`, `queue.rs`, `helpers.rs`, `worker.rs` + `worker/`) and `src/filter.rs`; all UI and styling code is centralized in `src/ui/` (`mod.rs`, `main_window.rs` + `main_window/`, `toolbar.rs`, `panels.rs`, `adv_search.rs`, `batch_convert.rs`, `browser_actions.rs`, `dialogs.rs` + `dialogs/`, `queue_panel.rs`, `quick_task.rs`, `table.rs`, `preview.rs` + `preview/`, `fonts.rs`, `i18n.rs` + `i18n/`, `theme.rs` + `theme/`).
- **Metadata inheritance**: the root `Cargo.toml` `[workspace.package]` defines the shared `version`, `edition`, `authors`, `license`, and `description`. New crates should inherit them via `*.workspace = true`.
- **Security rules**:
  - Every extraction path must pass through `hyperzip_core::security::sanitize_archive_path`, which blocks Zip Slip, absolute paths, drive prefixes, NTFS ADS, and Windows reserved device names.
  - Streaming extraction must be wired into `ZipBombGuard` for live ratio/size cut-offs.
  - Sensitive material (for example the password vault) must go through Windows DPAPI and be wiped with `zeroize`.
  - MotW (`:Zone.Identifier`) inheritance and hard blocking of RTLO/bidi names (`block_rtlo_names = true`) are enabled by default.
- **No console flash**: `hyperzip-gui` uses `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]`; shell actions must never spawn a visible `cmd`/`powershell` window.

---

## 4. Documentation Rules

- Documentation lives in `docs/`, split by language (`zh-cn/`, `en-us/`), and each language is further split into:
  - `user-guide/`: end-user material (formats, security & privacy, CLI reference, themes).
  - `developer-guide/`: contributor material (architecture, build & release, UI translation).
- **The two languages must stay in one-to-one sync**: when a document is added, renamed, or removed, mirror the change on the other side with the same file name and section order.
- When CLI flags, defaults, or behavior change, update `user-guide/cli-guide.md` in both languages. When the release pipeline changes, update `developer-guide/building-and-release.md`.
- The root `README.md` / `README.zh-CN.md` stay user-facing (overview, installation, usage, documentation index, license). Build and CI details belong in `docs/*/developer-guide/`.

---

## 5. CI/CD & Releases

The repository has three workflows: [.github/workflows/ci.yml](.github/workflows/ci.yml), [.github/workflows/release.yml](.github/workflows/release.yml), and [.github/workflows/fuzz.yml](.github/workflows/fuzz.yml).

- **CI (`ci.yml`)**: on pushes and pull requests to `main`, runs `cargo fmt --all -- --check`, `cargo check --workspace --tests`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` on `windows-latest`.
- **Release (`release.yml`)**: triggered by pushing a `v*` tag or manually via `workflow_dispatch` with an optional `tag` input.
  - **`verify` job**: runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`.
  - **`build` job**: on `windows-latest`, runs `cargo build --release -p hyperzip-gui -p hyperzip-cli -p hyperzip-shell` (fat-LTO + static CRT via `.cargo/config.toml`) to compile `hyperzip-gui`, `hyperzip-cli`, and `hyperzip-shell`, packages `HyperZip-win-x64.zip` (`HyperZip.exe`, `hzip.exe`, `hyperzip_shell.dll`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, `portable.flag`), and uploads it as the `hyperzip` artifact.
  - **`release` job**: runs only for tag pushes or a non-empty `tag` input; extracts the matching version section from `CHANGELOG.md` (falling back to the last commit message) and publishes `dist/*` as GitHub Release assets.
- **Fuzz (`fuzz.yml`)**: runs weekly (Mondays 03:00 UTC) or via `workflow_dispatch` to execute `cargo fuzz run fuzz_parsers`.
- Full build, packaging, and release steps: [Build & Release](docs/en-us/developer-guide/building-and-release.md).

---

## 6. Commit & Pull Request Conventions

### Commit messages

Follow Conventional Commits:

- `feat:` new feature
- `fix:` bug fix
- `refactor:` refactor without external behavior change
- `perf:` performance improvement
- `docs:` documentation
- `test:` new or updated tests
- `chore:` build config, dependencies, or chores
- `translate:` localization changes

Examples:

```text
fix: coalesce multi-select Explorer right-click compression into a single archive
refactor: split hyperzip-gui app.rs into modular files
```

### Pre-PR checklist

1. `cargo test --workspace` passes locally.
2. No meaningless compiler warnings and no leftover debug files.
3. Changes to core parsers, security policies, or public APIs come with tests in `crates/hyperzip-core/tests/`.
4. Related documentation is updated (`README.md` / `docs/`, both languages).

---

## 7. Issues & Security Reports

- **Feature requests and bugs**: include reproduction steps, OS version, Rust version, and — when relevant — a minimal archive sample. Use the issue templates in `.github/ISSUE_TEMPLATE/`.
- **Security vulnerabilities** (path traversal bypasses, undetected zip bombs, parser crashes/out-of-bounds): do not publish a working PoC in a public issue. Report privately as described in [SECURITY.md](SECURITY.md).
