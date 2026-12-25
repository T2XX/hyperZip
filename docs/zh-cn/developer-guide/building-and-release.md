# 构建与发布指南

本文档说明如何在本地编译 HyperZip、如何组装便携包，以及 GitHub Actions 自动发布流水线的工作方式。

---

## 1. 工具链要求

- Windows 10 (21H2+) 或 Windows 11（`x86_64`）
- Rust：`rustup` + `stable-x86_64-pc-windows-msvc`
- Visual Studio C++ 生成工具与 Windows SDK（提供 `rc.exe`，用于嵌入图标与清单资源）
- 仓库已内置 [`.cargo/config.toml`](../../../.cargo/config.toml)：配置了 crates 镜像源，并对 MSVC 目标开启 `+crt-static`。除有意取消静态 CRT 外，请勿覆盖 `RUSTFLAGS`。

---

## 2. 本地构建

```powershell
# 编译检查
cargo check --workspace

# 单元测试 + 集成测试 + 安全测试
cargo test --workspace

# 开发模式启动桌面端原生 GUI
cargo run -p hyperzip-gui --bin hyperzip

# 命令行冒烟测试
cargo run -p hyperzip-cli -- info

# 编译全部 Release 产物
cargo build --release --workspace
```

Release 产物位于 `target\release\`：

| 产物 | Crate | 说明 |
| :--- | :--- | :--- |
| `hyperzip.exe` | `hyperzip-gui` | `WINDOWS_GUI` 子系统，不会弹出控制台黑框 |
| `hzip.exe` | `hyperzip-cli` | 命令行工具，支持 NDJSON 结构化进度 |
| `hyperzip_shell.dll` | `hyperzip-shell` | Win11 `IExplorerCommand` COM DLL |

编译配置定义在根 [Cargo.toml](../../../Cargo.toml)：`lto = "fat"`、`codegen-units = 1`、`strip = "symbols"`、`panic = "abort"`。桌面端（`hyperzip-gui`）与命令行（`hyperzip-cli`）均以 `mimalloc` 作为全局内存分配器。

---

## 3. 本地打包便携版

CI 只产出一个分发物：便携 zip。本地可用以下命令先构建三个 Release 目标：

```powershell
cargo build --release -p hyperzip-gui -p hyperzip-cli -p hyperzip-shell
```

然后组装并打包便携目录：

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

空的 `portable.flag` 会让压缩包进入绿色便携模式：配置与 DPAPI 密码本写在可执行文件同目录，而不是 `%APPDATA%`。

如果只需要单个自包含的 GUI 可执行文件：

```powershell
cargo build --release -p hyperzip-gui --bin hyperzip
New-Item -ItemType Directory -Force -Path dist | Out-Null
Copy-Item -Force target\release\hyperzip.exe dist\HyperZip.exe
```

### MSI 与 Winget

[`packaging/`](../../../packaging/) 中是**未纳入自动化**的模板：

- `hyperzip.wxs` — WiX MSI 定义
- `hyperzip.winget.yaml` — Winget singleton 清单

每次发版需要人工更新其中的 `PackageVersion`、安装包 URL 与 `InstallerSha256`；目前没有任何流水线负责构建或发布它们。

---

## 4. GitHub Actions 流水线（CI、Release 与 Fuzz）

仓库包含三个工作流：

- **CI**（`.github/workflows/ci.yml`）：推送到 `main` 或发起 Pull Request 时，在 `windows-latest` 上运行 `cargo fmt --all -- --check`、`cargo check --workspace --tests`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`。
- **Release**（`.github/workflows/release.yml`）：推送 `v*` 标签或手动触发时，先执行同样的格式、Clippy 与测试门禁（`verify` 任务），通过后才构建便携包并按需发布 GitHub Release。
- **Fuzz**（`.github/workflows/fuzz.yml`）：每周一 03:00 UTC 定时或手动触发，使用 nightly Rust 与 `cargo-fuzz` 运行 `fuzz_parsers`。

### Release 触发方式

| 触发条件 | 行为 |
| :--- | :--- |
| 推送匹配 `v*` 的标签 | 测试门禁通过并构建完成后，用该标签发布 GitHub Release |
| 手动运行且 `tag` 输入为空 | 测试门禁通过并构建后，只上传制品，不发布 Release |
| 手动运行且填写 `tag` | 测试门禁通过并构建完成后，用该标签发布 Release |

### Release 任务依赖

```text
verify (windows-latest) ──needs──▶ build (windows-latest) ──needs──▶ release (ubuntu-latest)
   Clippy + 单元/集成测试           产物 hyperzip                     把 dist/* 作为 Release 附件发布
```

### `verify` 任务 —— Verify (Clippy & Tests)

1. `actions/checkout@v6` 检出代码，`dtolnay/rust-toolchain@stable`（含 `clippy` 组件）安装工具链。
2. `Swatinem/rust-cache@v2`（缓存键 `verify`）复用 `target/` 缓存。
3. 执行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`；任一命令返回非零退出码即阻断后续构建与发布。MSVC 静态 CRT 参数由仓库内置 `.cargo/config.toml` 提供。

### `build` 任务 —— HyperZip (Portable win-x64)

仅在 `verify` 成功后执行：

1. `actions/checkout@v6` —— 检出打标签（或手动触发）对应的提交。
2. `dtolnay/rust-toolchain@stable` —— 安装 stable MSVC 工具链。
3. `Swatinem/rust-cache@v2`（缓存键 `portable`）—— 复用 `target/` 缓存加速构建。
4. 构建三个 Release 目标（静态 CRT 参数来自 `.cargo/config.toml`）：
   ```powershell
   cargo build --release -p hyperzip-gui -p hyperzip-cli -p hyperzip-shell
   ```
5. 组装 `dist\portable\`（`HyperZip.exe`、`hzip.exe`、`hyperzip_shell.dll`、`LICENSE`、`THIRD_PARTY_NOTICES.md` 与空文件 `portable.flag`），压缩为 `dist\HyperZip-win-x64.zip`。
6. `actions/upload-artifact@v4` —— 以制品名 **`hyperzip`** 上传该 zip；`if-no-files-found: error` 保证构建异常时直接失败。

### `release` 任务 —— Publish GitHub Release

仅在「推送 `v*` 标签」或「`tag` 输入非空」时执行；该任务单独申请 `contents: write` 权限（工作流级权限为只读）。

1. 检出仓库，再用 `actions/download-artifact@v4`（`pattern: hyperzip`、`merge-multiple: true`）把制品下载到 `dist/`。
2. 优先从 `CHANGELOG.md` 提取匹配版本章节写入 `RELEASE_NOTES.md`；若未匹配则回退到最后一条提交信息（`git log -1 --pretty=%B`）。
3. `softprops/action-gh-release@v2`：
   - `tag_name` / `name`：优先取 `tag` 输入，否则取触发的标签（`github.ref_name`）
   - `body_path: RELEASE_NOTES.md` 并开启 `generate_release_notes: true`（自动追加提交列表）
   - `fail_on_unmatched_files: true` —— `dist/*` 为空时直接失败
   - 把 `dist/` 下所有文件作为 Release 附件上传

认证使用 GitHub 临时令牌 `secrets.GITHUB_TOKEN`，无需额外配置任何 Secret。

### 流水线刻意不做的事

- **不构建 / 不发布 MSI 与 Winget 包。** 相关模板需人工维护。
- **不做多架构、代码签名或商店打包。** 产物仅为未签名的 `win-x64`。

---

## 5. 发版步骤

1. 修改根 [Cargo.toml](../../../Cargo.toml) 中的 `[workspace.package].version`，并用 `cargo check --workspace` 刷新 `Cargo.lock`。
2. 更新 [CHANGELOG.md](../../../CHANGELOG.md)。
3. 提交改动（`chore: release vX.Y.Z`）。
4. 打标签并推送：
   ```powershell
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```
5. 观察 **Release** 工作流。Release 正文由「标签提交信息 + GitHub 自动生成的提交列表」组成，建议把标签提交信息写成可读的变更摘要。
6. 确认 Release 附件中的 `HyperZip-win-x64.zip`；如需对已有标签补发，可手动运行工作流并填写 `tag` 输入。
