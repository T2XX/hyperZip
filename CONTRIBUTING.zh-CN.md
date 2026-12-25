<div align="center">

# 贡献指南（CONTRIBUTING）

<a href="./CONTRIBUTING.md">English</a> | <b>简体中文</b>

</div>

感谢你关注并参与 **HyperZip** 的开发！本指南说明本地环境搭建、代码约定、CI/CD 流水线以及提交 Pull Request 的流程。

---

## 1. 开发环境要求

- **操作系统**：Windows 10 (21H2+) 或 Windows 11（x64）
- **Rust 工具链**：`rustup` + `stable-x86_64-pc-windows-msvc`
  ```powershell
  # 若未安装 Rustup，可通过 winget 快速安装
  winget install --id Rustlang.Rustup -e
  ```
- **C++ 生成工具与 SDK**：Visual Studio C++ 生成工具（含 `MSVC` 与 `Windows SDK` 中的 `rc.exe`，用于嵌入图标与高 DPI 清单）
- **镜像配置**：仓库根目录 [.cargo/config.toml](.cargo/config.toml) 已预配置 `rsproxy.cn` 稀疏索引与 Windows 静态 CRT（`+crt-static`）链接参数。

---

## 2. 常用开发命令

```powershell
# 1. 快速检查整个工作区编译状态
cargo check --workspace

# 2. 运行全部单元测试与集成/安全测试
cargo test --workspace

# 3. 开发模式启动桌面端原生 GUI
cargo run -p hyperzip-gui --bin hyperzip

# 4. 编译全部 Release 产物（hyperzip.exe / hzip.exe / hyperzip_shell.dll）
cargo build --release --workspace

# 5. 运行 Criterion 微基准测试
cargo bench -p hyperzip-core

# 6. （可选）从 assets/hyperzip.svg 重新生成图标
cargo run --release -p hyperzip-gui --example gen_icon
```

### 模糊测试（Fuzzing）

`fuzz/` 独立于主工作区，需在安装 `cargo-fuzz` 与 nightly 工具链后运行：

```powershell
rustup toolchain install nightly
cargo install cargo-fuzz
cargo +nightly fuzz run fuzz_parsers --manifest-path fuzz/Cargo.toml
```

---

## 3. 代码组织与设计约定

- **分层边界**：
  - `crates/hyperzip-win`：仅放 Windows 原生 API 封装（SIMD/大小核调度、DPAPI、NTFS 预分配、`ITaskbarList3`、剪贴板 `CF_HDROP`、虚拟拖拽、DWM 强调色、MotW、AMSI/Defender、Windows Hello、Shell 注册与批处理合并）。
  - `crates/hyperzip-core`：核心压缩/解压引擎、格式后端、安全盾、容错恢复、哈希、强密码/弱口令检测、编码探测与共享配置，不得引入任何 GUI 依赖。
  - `crates/hyperzip-shell`：Windows 11 `IExplorerCommand` COM DLL，保持轻量。
  - `crates/hyperzip-cli`：`hzip.exe` 命令行工具。
  - `crates/hyperzip-gui`：桌面端 `hyperzip.exe`，逻辑代码位于 `src/app/`（`mod.rs`、`state.rs`、`launch.rs`、`lifecycle.rs`、`appearance.rs`、`clipboard.rs`、`vault.rs`、`queue.rs`、`helpers.rs`、`worker.rs` + `worker/`）与 `src/filter.rs`，全部界面与样式代码集中位于 `src/ui/`（`mod.rs`、`main_window.rs` + `main_window/`、`toolbar.rs`、`panels.rs`、`adv_search.rs`、`batch_convert.rs`、`browser_actions.rs`、`dialogs.rs` + `dialogs/`、`queue_panel.rs`、`quick_task.rs`、`table.rs`、`preview.rs` + `preview/`、`fonts.rs`、`i18n.rs` + `i18n/`、`theme.rs` + `theme/`）。
- **元数据继承**：根 `Cargo.toml` 的 `[workspace.package]` 定义了统一的 `version`、`edition`、`authors`、`license`、`description`，新增 crate 请优先通过 `*.workspace = true` 继承。
- **安全约定**：
  - 所有解压路径必须经过 `hyperzip_core::security::sanitize_archive_path` 校验，拦截 Zip Slip、绝对路径、盘符前缀、NTFS ADS 与 Windows 保留设备名。
  - 流式解压应接入 `ZipBombGuard` 实时计数熔断。
  - 涉及敏感信息（如密码本）必须走 Windows DPAPI，并使用 `zeroize` 清理内存。
  - 解压默认开启 MotW (`:Zone.Identifier`) 继承与 RTLO 双向反转字符硬拦截（`block_rtlo_names = true`）。
- **无控制台黑框**：`hyperzip-gui` 使用 `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]`，右键菜单与 Shell 动作不得弹出 cmd/powershell 黑框。

---

## 4. 文档约定

- 文档位于 `docs/`，按语言分目录（`zh-cn/`、`en-us/`），每种语言下再分为：
  - `user-guide/`：面向使用者的说明（格式支持、安全与隐私、CLI 手册、主题）。
  - `developer-guide/`：面向贡献者的说明（架构、构建与发布、界面翻译）。
- **中英双语文档必须一一对应**：新增、重命名或删除文档时，两侧同步调整，文件名与章节顺序保持一致。
- CLI 参数、默认值或行为变化时，同步更新两种语言的 `user-guide/cli-guide.md`；发布流程变化时，更新 `developer-guide/building-and-release.md`。
- 根目录的 `README.md` 与 `README.zh-CN.md` 只放用户视角的内容（简介、安装、使用、文档导航、协议），构建与 CI 细节归入 `docs/*/developer-guide/`。

---

## 5. CI/CD 与发布

仓库包含三条流水线：[.github/workflows/ci.yml](.github/workflows/ci.yml)、[.github/workflows/release.yml](.github/workflows/release.yml) 与 [.github/workflows/fuzz.yml](.github/workflows/fuzz.yml)。

- **CI（`ci.yml`）**：推送到 `main` 或发起 Pull Request 时，在 `windows-latest` 上运行 `cargo fmt --all -- --check`、`cargo check --workspace --tests`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`。
- **Release（`release.yml`）**：推送 `v*` 标签，或手动运行（`workflow_dispatch`）并可选填写 `tag` 输入时触发。
  - **`verify` 任务**：运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`。
  - **`build` 任务**：在 `windows-latest` 上运行 `cargo build --release -p hyperzip-gui -p hyperzip-cli -p hyperzip-shell`（fat-LTO + `.cargo/config.toml` 静态 CRT）编译 `hyperzip-gui`、`hyperzip-cli`、`hyperzip-shell`，打包 `HyperZip-win-x64.zip`（含 `HyperZip.exe`、`hzip.exe`、`hyperzip_shell.dll`、`LICENSE`、`THIRD_PARTY_NOTICES.md`、`portable.flag`）并上传为制品 `hyperzip`。
  - **`release` 任务**：仅在标签推送或填写 `tag` 时执行，优先从 `CHANGELOG.md` 提取对应版本章节作为正文（未找到时回退到最后一条提交信息），把 `dist/*` 作为附件发布 GitHub Release。
- **Fuzz（`fuzz.yml`）**：每周一 03:00 UTC 定时或手动触发，运行 `cargo fuzz run fuzz_parsers`。
- 完整的构建、打包与发版步骤见 [构建与发布指南](docs/zh-cn/developer-guide/building-and-release.md)。

---

## 6. Commit 与 Pull Request 规范

### Commit 消息格式

采用 Conventional Commits 风格：

- `feat:` 新功能
- `fix:` 修复问题
- `refactor:` 重构（不改变外部行为）
- `perf:` 性能优化
- `docs:` 文档更新
- `test:` 新增或修改测试
- `chore:` 构建配置、依赖或杂项
- `translate:` 语言翻译

示例：

```text
fix: coalesce multi-select Explorer right-click compression into a single archive
refactor: split hyperzip-gui app.rs into modular files
```

### 提交 PR 前自检清单

1. 本地运行 `cargo test --workspace` 且全部通过。
2. 未引入无意义的编译警告或临时调试文件。
3. 变更涉及核心解析器、安全策略或公共 API 时，已在 `crates/hyperzip-core/tests/` 补充对应测试。
4. 同步更新相关文档（`README.md` / `docs/` 中英双语）。

---

## 7. 问题反馈与安全漏洞

- **功能建议与 Bug**：请在 Issue 中附上复现步骤、操作系统版本、Rust 版本以及（如适用）最小复现归档样本信息。
- **安全漏洞**（如路径穿越绕过、解压炸弹未拦截、解析器崩溃/越界）：请勿在公开 Issue 中直接披露可利用 PoC，按 [SECURITY.zh-CN.md](SECURITY.zh-CN.md) 的渠道私密报告。
