# Build & Release

How to compile HyperZip locally, assemble the portable package, and how the automated GitHub Actions release pipeline works.

---

## 1. Toolchain Prerequisites

- Windows 10 (21H2+) or Windows 11 on `x86_64`
- Rust: `rustup` + `stable-x86_64-pc-windows-msvc`
- Visual Studio C++ Build Tools with the Windows SDK (provides `rc.exe` for icon / manifest embedding)
- The repository ships [`.cargo/config.toml`](../../../.cargo/config.toml), which pins a crates mirror and enables `+crt-static` for the MSVC target — do not override `RUSTFLAGS` unless you intend to drop static CRT linking.

---

## 2. Local Build

```powershell
# Compile check
cargo check --workspace

# Unit + integration + security tests
cargo test --workspace

# Run the desktop GUI in development mode
cargo run -p hyperzip-gui --bin hyperzip

# CLI smoke check
cargo run -p hyperzip-cli -- info

# Build every release artifact
cargo build --release --workspace
```

Release binaries land in `target\release\`:

| Artifact | Crate | Notes |
| :--- | :--- | :--- |
| `hyperzip.exe` | `hyperzip-gui` | `WINDOWS_GUI` subsystem, no console flash |
| `hzip.exe` | `hyperzip-cli` | Console tool, NDJSON progress support |
| `hyperzip_shell.dll` | `hyperzip-shell` | Win11 `IExplorerCommand` COM DLL |

Profiles are defined in the root [Cargo.toml](../../../Cargo.toml): `lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`. Both the desktop app (`hyperzip-gui`) and the CLI (`hyperzip-cli`) use `mimalloc` as their global allocator.

---

## 3. Packaging a Portable Build Locally

The CI pipeline produces exactly one distributable: a portable zip. Reproduce it locally by building the three release targets first:

```powershell
cargo build --release -p hyperzip-gui -p hyperzip-cli -p hyperzip-shell
```

Then assemble and compress the portable folder:

```powershell
New-Item -ItemType Directory -Force dist\portable | Out-Null
Copy-Item target\release\hyperzip.exe dist\portable\HyperZip.exe
Copy-Item target\release\hzip.exe dist\portable\hzip.exe
Copy-Item target\release\hyperzip_shell.dll dist\portable\hyperzip_shell.dll
Copy-Item LICENSE dist\portable\LICENSE
Copy-Item THIRD_PARTY_NOTICES.md dist\portable\THIRD_PARTY_NOTICES.md
New-Item -ItemType File -Force dist\portable\portable.flag | Out-Null
Compress-Archive -Path dist\portable\* -DestinationPath dist\HyperZip-win-x64.zip -Force
```

The empty `portable.flag` puts the package into portable mode: configuration and the DPAPI vault are written next to the executables instead of `%APPDATA%`.

If you only need a single self-contained GUI binary:

```powershell
cargo build --release -p hyperzip-gui --bin hyperzip
New-Item -ItemType Directory -Force -Path dist | Out-Null
Copy-Item -Force target\release\hyperzip.exe dist\HyperZip.exe
```

### MSI & Winget

[`packaging/`](../../../packaging/) contains non-automated templates:

- `hyperzip.wxs` — WiX MSI definition
- `hyperzip.winget.yaml` — Winget singleton manifest

Both need the `PackageVersion`, installer URL, and `InstallerSha256` fields updated by hand for each version; no workflow builds or publishes them yet.

---

## 4. GitHub Actions Pipelines (CI, Release & Fuzz)

The repository has three workflows:

- **CI** (`.github/workflows/ci.yml`): on pushes and pull requests to `main`, runs `cargo fmt --all -- --check`, `cargo check --workspace --tests`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` on `windows-latest`.
- **Release** (`.github/workflows/release.yml`): on `v*` tag pushes or manual dispatch, runs the same format, Clippy, and test gate (`verify` job) before building the portable package and optionally publishing a GitHub Release.
- **Fuzz** (`.github/workflows/fuzz.yml`): runs weekly (Mondays 03:00 UTC) or on manual dispatch using nightly Rust + `cargo-fuzz` to run `fuzz_parsers`.

### Release triggers

| Trigger | Behavior |
| :--- | :--- |
| `push` of a tag matching `v*` | Pass verification, build, then publish a GitHub Release for that tag |
| `workflow_dispatch` with an empty `tag` input | Pass verification, build, and upload the artifact only — no Release |
| `workflow_dispatch` with `tag` filled in | Pass verification, build, then publish a Release named after that tag |

### Release job graph

```text
verify (windows-latest) ──needs──▶ build (windows-latest) ──needs──▶ release (ubuntu-latest)
   Clippy + tests                  artifact: hyperzip                  publishes dist/* as Release assets
```

### `verify` job — Verify (Clippy & Tests)

1. Checks out the commit with `actions/checkout@v6` and installs stable Rust (with the `clippy` component) via `dtolnay/rust-toolchain@stable`.
2. Reuses `target/` via `Swatinem/rust-cache@v2` with cache key `verify`.
3. Runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`. Any non-zero exit blocks build and release. Static CRT flags come from the repository's `.cargo/config.toml`.

### `build` job — HyperZip (Portable win-x64)

Runs only after `verify` succeeds:

1. `actions/checkout@v6` — checkout the tagged (or dispatched) commit.
2. `dtolnay/rust-toolchain@stable` — install the stable MSVC toolchain.
3. `Swatinem/rust-cache@v2` with cache key `portable` — reuse `target/` between runs.
4. Build the three release targets (`+crt-static` comes from `.cargo/config.toml`):
   ```powershell
   cargo build --release -p hyperzip-gui -p hyperzip-cli -p hyperzip-shell
   ```
5. Assemble `dist\portable\` — `HyperZip.exe`, `hzip.exe`, `hyperzip_shell.dll`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, and an empty `portable.flag` — then compress to `dist\HyperZip-win-x64.zip`.
6. `actions/upload-artifact@v4` — upload the zip as artifact **`hyperzip`** (`if-no-files-found: error`, so a broken build fails loudly).

### `release` job — Publish GitHub Release

Runs only when the run was triggered by a `v*` tag push **or** the `tag` input is non-empty. It requests `contents: write` (the workflow-level permission is read-only).

1. Checkout, then `actions/download-artifact@v4` with `pattern: hyperzip` and `merge-multiple: true` into `dist/`.
2. Extract the matching version section from `CHANGELOG.md` into `RELEASE_NOTES.md`, falling back to `git log -1 --pretty=%B` if no section matches.
3. `softprops/action-gh-release@v2`:
   - `tag_name` / `name`: the `tag` input, falling back to the pushed tag (`github.ref_name`)
   - `body_path: RELEASE_NOTES.md` plus `generate_release_notes: true` (auto-appended commit list)
   - `fail_on_unmatched_files: true` — the run fails if `dist/*` is empty
   - uploads every file in `dist/` as a Release asset

Authentication uses the ephemeral `secrets.GITHUB_TOKEN`; no extra secrets are required.

### What the pipeline intentionally does not do

- **No MSI / Winget publishing.** Those templates are maintained manually.
- **No multi-arch, code signing, or Store packaging.** The artifact is unsigned `win-x64` only.

---

## 5. Cutting a Release

1. Bump `[workspace.package].version` in the root [Cargo.toml](../../../Cargo.toml) and refresh `Cargo.lock` (`cargo check --workspace`).
2. Update [CHANGELOG.md](../../../CHANGELOG.md).
3. Commit the release changes (`chore: release vX.Y.Z`).
4. Tag and push:
   ```powershell
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```
5. Watch the **Release** workflow. The published release body is the tag commit message plus GitHub's auto-generated notes — write a descriptive tag commit message if you want readable notes.
6. Verify `HyperZip-win-x64.zip` in the release assets and, if needed, re-run the workflow manually with the `tag` input to publish against an existing tag.
