<div align="center">

<img src="assets/hyperzip.png" alt="HyperZip Logo" width="128" height="128" />

# HyperZip

**基于 Rust 的 Windows 10/11 高性能多格式压缩与解压工具**

*单文件运行 · 无控制台黑框 · 异构大小核调度 · 支持 30 种归档与镜像格式*

<p>
  <a href="https://github.com/ns2250225/hyperZip/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/ns2250225/hyperZip/release.yml?style=flat-square&label=build" alt="Build Status" /></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square&logo=windows" alt="Platform" />
  <img src="https://img.shields.io/badge/Language-Rust%202021-DEA584?style=flat-square&logo=rust" alt="Language" />
  <img src="https://img.shields.io/badge/Formats-30%20Supported-2EA44F?style=flat-square" alt="Formats" />
  <img src="https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-blue?style=flat-square" alt="License" />
</p>

<p>
  <a href="./README.md">English</a> | <b>简体中文</b>
</p>

</div>

---

## 项目简介

**HyperZip** 是一款使用纯 Rust 编写的 Windows 压缩与归档管理工具。桌面端、`hzip` 命令行与 Win11 右键扩展共用 `hyperzip-core`、`hyperzip-win`、`hyperzip.json` 配置与 DPAPI 加密密码本（`vault.dpapi.json`）。

| 组件 | 产物 | 说明 |
| :--- | :--- | :--- |
| **桌面端** | `HyperZip.exe` | 独立 egui / eframe 原生 GUI，零 WebView 依赖，静态 CRT 链接，单文件便携运行 |
| **命令行工具** | `hzip.exe` | 面向脚本自动化的高性能 CLI，支持 NDJSON 结构化进度输出 |
| **Win11 右键扩展** | `hyperzip_shell.dll` | 原生 `IExplorerCommand` 一级右键菜单 COM 组件，自动读取已注册的 `HyperZip.exe` 并唤起 |

---

## 主要功能

- **硬件加速与大小核调度**：运行时自动探测 SIMD 指令集（`AVX2` / `AES-NI` / `PCLMULQDQ`），支持 Windows P/E 大小核绑核（全核 / 仅 P 核 / 仅 E 核后台模式）与 NTFS `SetEndOfFile` 空间预分配。
- **30 种格式与智能策略**：主流归档完整读写、复合 `.tar.*`（含 `.tar.br`）零临时文件流式编解码、`.lz4`/`.br` 单流读写、`.iso`（UDF ECMA-167 / ISO 9660 / Joliet）及 `.msi` / `.exe` SFX / NSIS / Inno 安装包只读拆包；内置 Smart Store / Smart Extract 与跨平台文件名编码识别。
- **安全、隐私与容错恢复**：默认拦截 Zip Slip、Zip Bomb、符号链接逃逸、RTLO 双向反转字符与双重扩展名；支持 MotW (`:Zone.Identifier`) 继承、Windows Defender / AMSI 扫描、隐私模式打包、Windows Hello 密码本解锁；支持损坏归档抢救、分卷免拼接直读与并发哈希校验（`BLAKE3` / `SHA-256` / `CRC32`）。
- **共享工作流**：支持在压缩包内直接添加或删除条目（ZIP / 7z / TAR 系列）、解压冲突策略（每次询问 / 覆盖 / 跳过 / 自动重命名）、哈希计算与校验清单弹窗、后台任务队列（并发上限、速度限制、完成通知、自动关机）、标准 **PAR2 恢复集**（生成 / 校验 / 修复，CLI 同样可用）、打开归档后自动运行的后台“完整性健康度”面板，以及压缩包对比与增量补丁生成。
- **Windows 原生桌面体验**：百万级条目虚拟滚动、Everything 风格实时筛选、流式全文搜索（按条目有界读取、可取消、命中可预览）、免解压预览（`Space` / 双击，支持代码高亮、JSON、Markdown、图片与 Hex）、系统剪贴板 `CF_HDROP` 文件粘贴与复制（`Ctrl+V` 粘贴文件到压缩列表、复制选中条目到资源管理器）、虚拟文件流拖出（直接按住已选中的列表行拖到资源管理器/桌面，或按住「拖出」按钮）、`ITaskbarList3` 任务栏进度同步与无黑框紧凑进度窗。
- **主题与多语言**：内置 9 套兼容预设强调色种子、Mica / Mica Alt / Acrylic 原生窗口材质、透明度/圆角/行高微调、基于单一 `#RRGGBB` 种子的强调色派生，以及 `ui_scale`（`75%`–`175%`，快捷键 `Ctrl +/-/0`）与 `language` 配置，内置简体中文 / English / 日本語界面（无需外部语言包或运行时导入）。

---

## 快速开始

### 环境要求

- Windows 10 (21H2+) 或 Windows 11 (`x86_64`)
- Rust 工具链（`rustup` + `stable-x86_64-pc-windows-msvc`）
- Visual Studio C++ 生成工具 & Windows SDK（含 `rc.exe` 用于嵌入图标与清单资源）

### 构建与运行

```powershell
# 运行全工作区单元测试与集成测试
cargo test --workspace

# 启动桌面端（egui 原生 GPU 界面）
cargo run -p hyperzip-gui --bin hyperzip

# 运行命令行工具 hzip
cargo run -p hyperzip-cli -- info

# 编译全部 Release 产物
cargo build --release --workspace
```

### 打包分发

- **GitHub Actions 自动打包**：推送 `v*` 标签会自动构建、发布 GitHub Release 并上传 `hyperzip`（`HyperZip-win-x64.zip` 便携包，内含 `HyperZip.exe`、`hzip.exe`、`hyperzip_shell.dll` 与 `portable.flag`）。
  - 手动运行 `.github/workflows/release.yml` 时默认只产出制品；填写 `tag` 输入则同时发布 Release。
- **本地打包单文件版**：
  ```powershell
  cargo build --release -p hyperzip-gui --bin hyperzip
  New-Item -ItemType Directory -Force -Path dist | Out-Null
  Copy-Item -Force target\release\hyperzip.exe dist\HyperZip.exe
  ```

### 命令行示例

```powershell
# 查看本机硬件加速能力与支持格式
hzip info

# E 核极速压缩与智能解压（完整参数请查阅 cli-guide.md）
hzip a backup.zip ./src --preset fast --core-mode e-only
hzip x backup.zip -o ./out --smart
```

### 右键菜单与便携模式

- **注册 / 卸载右键菜单**（免管理员权限）：
  ```powershell
  .\dist\HyperZip.exe --register-shell
  .\dist\HyperZip.exe --unregister-shell
  ```
- **绿色便携模式**：在 `HyperZip.exe` 同目录放置空文件 `portable.flag`（或 `hyperzip.portable` / `hyperzip.json`），或传入 `--portable` 参数 / 设置环境变量 `HYPERZIP_PORTABLE=1`。

---

## 文档导航

完整文档提供 [**简体中文 (`docs/zh-cn/`)**](./docs/zh-cn/README.md) 与 [**English (`docs/en-us/`)**](./docs/en-us/README.md)：

| 文档 | 适用对象 | 内容说明 |
| :--- | :--- | :--- |
| [**安全与隐私**](./docs/zh-cn/security-privacy.md) | 所有用户 | MotW 继承、RTLO/双重扩展名拦截、Defender/AMSI、隐私打包、Windows Hello |
| [**支持格式与智能策略**](./docs/zh-cn/formats.md) | 所有用户 | 30 种格式说明、Smart Store/Extract、编码识别、分卷直读、容错恢复与路线图 |
| [**`hzip` 命令行参考手册**](./docs/zh-cn/cli-guide.md) | 命令行用户 / 运维 | `hzip.exe` 全部子命令、常用参数、哈希/恢复/密码本及脚本用法 |
| [**主题系统与外观指南**](./docs/zh-cn/themes.md) | 所有用户 | 9 套预设强调色种子、Windows 原生窗口材质、外观微调与强调色派生 |
| [**界面翻译指南**](./docs/zh-cn/i18n-locales.md) | 译者 / 社区贡献者 | 内置多语言说明（`ui/i18n.rs`）与翻译规范 |
| [**系统架构设计文档**](./docs/zh-cn/architecture.md) | 开发者 / 贡献者 | Workspace 分层、源码模块说明、无锁流水线、安全校验阈值与 Shell 合并原理 |

---

## 实测参考

> 测试环境：Windows 11 x64，异构 12 核 (8P + 4E)，`AVX2 + AES-NI + PCLMULQDQ`

| 指标项 | 实测结果 |
| :--- | :--- |
| 单文件 GUI 体积 (`HyperZip.exe`) | **14.88 MB**（静态 CRT，零第三方 DLL，`WINDOWS_GUI` 子系统） |
| CLI 体积 (`hzip.exe`) / Shell DLL | **7.84 MB** / **0.38 MB** |
| 4,000 × 4 KB 小文件 `.tar.zst` 流式压缩 | **149 ms**（16.71 MB → 26.15 KB） |
| 32 MB 并发哈希吞吐 (`BLAKE3 + SHA-256 + CRC32`) | **1,502.5 MB/s** |

---

## 参与贡献

欢迎提交 Issue 与 Pull Request，请先阅读 [CONTRIBUTING.md](./CONTRIBUTING.md)。

## 开源协议

本项目采用以下任一协议双许可开源：

- [MIT 许可证](./LICENSE-MIT)
- [Apache 许可证 2.0](./LICENSE-APACHE)
