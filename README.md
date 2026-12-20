<div align="center">

<img src="assets/hyperzip.png" alt="HyperZip V2.0 Logo" width="128" height="128" />

# HyperZip V2.0

**基于 Rust 构建的 Windows 10/11 极致性能多格式压缩与解压工具**

*单文件绿色运行 · 无控制台黑框 · GPU 加速原生界面 · 异构大小核调度 · 24 种归档格式全覆盖*

![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=flat-square&logo=windows)
![Language](https://img.shields.io/badge/Language-Rust%202021-DEA584?style=flat-square&logo=rust)
![Formats](https://img.shields.io/badge/Formats-24%20Supported-2EA44F?style=flat-square)
![GUI](https://img.shields.io/badge/GUI-egui%20%2F%20eframe%20Native-6E5494?style=flat-square)

</div>

---

## 📖 项目简介

**HyperZip V2.0** 是一款使用纯 Rust 打造的现代化 Windows 压缩与归档管理工具，包含 **GPU 加速原生桌面端 (`HyperZip.exe`)**、**高性能命令行工具 (`hzip.exe`)** 以及 **Windows 11 原生右键菜单扩展 (`hyperzip_shell.dll`)**。

它采用零 WebView 原生架构与静态 CRT 链接，单文件即可无依赖运行，在提供百万级条目流畅浏览、免解压轻量预览与原生右键快捷操作的同时，深度融合 Windows 底层硬件与系统特性（SIMD 指令集、Intel/AMD P/E 大小核绑核、DPAPI 密码本、NTFS 预分配、`ITaskbarList3` 任务栏进度与 `IDataObject` 虚拟流拖拽）。

---

## ✨ 核心特性

### 1. 极致性能与硬件加速引擎
- **SIMD 运行时指令集探测**：自动识别本机 `AVX-512` / `AVX2` / `SSE4.2` / `AES-NI` / `PCLMULQDQ` / `NEON`，加速 `blake3`、`crc32fast`、`zlib-rs` 与 `zstd` 运算。
- **Windows P/E 大小核智能调度**：通过 `GetSystemCpuSetInformation` 与 `SetThreadSelectedCpuSets` 实现三种调度策略：
  - `all`：全核极速模式，榨干多核吞吐；
  - `p-only`：仅绑定性能核（P-Core）；
  - `e-only`：后台静音模式（仅能效核 E-Core），前台游戏/剪辑零掉帧。
- **并发与零拷贝 I/O**：自定义 `memmap2` + Rayon 中央目录并发 ZIP 解压器、四级有界无锁流水线，以及 Windows `SetFilePointerEx` + `SetEndOfFile` NTFS 空间预分配。
- **Smart Engine 智能优化**：
  - **Smart Store**：结合扩展名、文件头魔数与 Shannon 信息熵检测，自动对 `.jpg`/`.png`/`.mp4`/`.pdf` 等高熵已压缩数据直存，大幅节省压缩耗时；
  - **类型聚类固实排序**：创建 `.7z` 时按扩展名与文件类型聚类排序，显著提升固实压缩率；
  - **Smart Extract（智能解压）**：自动探测归档根目录结构——单根目录直接解压，多散落文件自动创建同名子文件夹，杜绝桌面“文件轰炸”。
- **跨平台编码自动防乱码**：基于 `chardetng` + `encoding_rs` 自动嗅探 `UTF-8` / `GBK` / `GB18030` / `Shift-JIS` / `Big5` / `EUC-KR` 文件名，支持界面一键实时重解码。

### 2. 全格式生态（支持 24 种格式）

| 类别 | 支持格式 | 能力说明 |
| :--- | :--- | :--- |
| **完整读写 (Full R/W)** | `.zip`, `.7z` | 支持 Store / Deflate (`zlib-rs`) / Zstd / BZip2 / 多线程 LZMA2 / LZMA / PPMd；支持 AES-256 加密、`.7z` 文件名/头加密、归档注释、包内增删改 |
| **复合零落盘流式读写** | `.tar`, `.tar.zst`/`.tzst`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2` | 管道直连编解码，**全程零中间 `.tar` 临时文件落盘** |
| **单流读写 / 只读** | `.gz`, `.zst`, `.xz`, `.bz2`, `.lz4` | 高速单文件流式压缩与解压（`.lz4` 为只读解压） |
| **只读归档与系统镜像** | `.rar` (含 RAR5), `.iso` (ISO 9660 + Joliet), `.cab`, `.wim`, `.dmg`, `.ar`, `.deb`, `.rpm`, `.cpio`, `.lzh`/`.lha`, `.vhd`, `.vhdx` | 支持直接浏览目录结构、解压提取、安全校验与内置轻量预览 |

### 3. 安全防护盾与数据容错恢复
- **Security Shield 安全防护盾**：默认拦截 **Zip Slip** 路径穿越、**Zip Bomb** 极端压缩比炸弹、**符号链接逃逸 (Symlink Escape)**、**NTFS 备用数据流 (ADS)** 及 Windows 保留设备名。
- **Reed-Solomon 恢复记录 (`.hrr`)**：基于 GF(2⁸) 纠错编码与分片 BLAKE3 校验，为任意归档生成可配置冗余度（5%–50%）的恢复记录，可数学重建局部损坏或比特翻转数据。
- **损坏归档抢救**：支持 `strict` / `skip-corrupt` / `best-effort` 容错策略，并内置原始 `PK\x03\x04` 局部文件头扫描器，可在中央目录损坏时抢救 ZIP 数据。
- **分卷与免拼接直读**：支持 `100MB` / `500MB` / `2GB` / `4GB` / `FAT32` / 自定义大小分卷，通过 `MultiVolumeReader` 透明读取多卷归档，无需预先合并。
- **一键哈希校验**：多线程并发计算 `BLAKE3` / `SHA-256` / `CRC32`，支持导出与验证标准 `.sha256` / `.blake3` 校验清单。
- **Windows DPAPI 加密密码本**：调用系统 `CryptProtectData` 加密保存常用解压密码，打开加密归档时可静默自动尝试解锁。

### 4. Windows 10/11 原生桌面融合体验
- **100 万级条目虚拟滚动**：原生 GPU 渲染（`egui`/`eframe`），支持 O(1) 虚拟表、关键字/正则实时筛选（内置 100 万条目压力测试按钮）。
- **免解压轻量预览**：选中文件按 `Space`（空格）或双击即可直接预览——支持代码语法高亮（`syntect`）、JSON 格式化、Markdown、常见图片格式及二进制 Hex 视图。
- **原生虚拟文件流拖出**：通过 Windows `IDataObject` + `CFSTR_FILEDESCRIPTORW` + `IStream` 实现选中条目直接拖出至桌面或资源管理器。
- **右键快捷菜单与无黑框紧凑进度窗**：
  - 免管理员（`HKCU`）一键注册/卸载右键菜单与文件关联，同时提供 Windows 11 `IExplorerCommand` COM DLL (`hyperzip_shell.dll`)；
  - 所有右键操作直接由单文件 `HyperZip.exe` 响应（无黑色命令行窗口闪现），自动弹出紧凑进度窗，同步 `ITaskbarList3` 任务栏进度，支持加密包内联输密码、一键定位输出目录与完成后自动关闭。
- **绿色便携模式**：程序同目录放置空文件 `portable.flag` 或启动时传入 `--portable`，自动切换零注册表便携模式，配置保存在本地目录。

---

## 🗂 项目架构

```text
hyperZip/
├── .cargo/config.toml              # 国内 crates 镜像源 (rsproxy.cn) + Windows 静态 CRT 配置
├── assets/                         # 矢量源图标 (hyperzip.svg)、高清图 (hyperzip.png) 与多分辨率 .ico
├── crates/
│   ├── hyperzip-win/               # Windows 原生层：SIMD/大小核调度、DPAPI、NTFS 预分配、任务栏进度、虚拟拖拽、Shell 注册
│   ├── hyperzip-core/              # 核心引擎：24 种格式编解码、流水线调度、安全盾、编码嗅探、RS 恢复记录、分卷、哈希、测试与基准
│   ├── hyperzip-shell/             # Windows 11 IExplorerCommand 原生右键菜单 COM DLL
│   ├── hyperzip-cli/               # `hzip.exe` 双模命令行工具（支持 NDJSON 结构化进度）
│   └── hyperzip-gui/               # `hyperzip.exe` 无黑框独立桌面端（嵌入图标、版本信息与 PerMonitorV2 高 DPI 清单）
├── fuzz/                           # `cargo-fuzz` 畸形输入模糊测试目标
├── packaging/                      # WiX MSI (`hyperzip.wxs`) 与 Winget (`hyperzip.winget.yaml`) 部署模板
└── prd.md                          # 产品需求与架构设计文档
```

---

## 🚀 快速构建与打包

项目根目录 [.cargo/config.toml](.cargo/config.toml) 已预配置国内镜像源（`rsproxy.cn` 稀疏索引，附清华 TUNA / 中科大 USTC 备选），国内网络可直接高速拉取依赖。

### 环境要求
- Windows 10 / 11 (x86_64)
- Rust 工具链 (`rustup` + `stable-x86_64-pc-windows-msvc`)
- Visual Studio C++ 生成工具 & Windows SDK（含 `rc.exe` 用于嵌入图标资源）

### 构建与测试命令

```powershell
# 1. 运行全工作区单元测试与安全/容错集成测试（15 项核心测试）
cargo test --workspace

# 2. 编译全部 Release 产物（静态链接 CRT，零第三方 DLL 运行时依赖）
cargo build --release --workspace

# 3. 仅打包独立单文件无黑框 GUI 程序（输出到 dist\HyperZip.exe）
cargo build --release -p hyperzip-gui --bin hyperzip
New-Item -ItemType Directory -Force -Path dist | Out-Null
Copy-Item -Force target\release\hyperzip.exe dist\HyperZip.exe

# 4. （可选）从 assets/hyperzip.svg 重新生成 PNG 与多分辨率 ICO 图标
cargo run --release -p hyperzip-gui --example gen_icon

# 5. （可选）运行 Criterion 微基准测试
cargo bench -p hyperzip-core
```

主要构建产物：
- `target/release/hyperzip.exe`（可复制为 `dist/HyperZip.exe`）：独立无黑框 GUI 桌面程序（约 **10.6 MB**）
- `target/release/hzip.exe`：高性能命令行工具（约 **5.6 MB**）
- `target/release/hyperzip_shell.dll`：Windows 11 `IExplorerCommand` 右键菜单 COM 扩展（约 **0.32 MB**）

---

## 🖱️ 桌面端与右键菜单使用说明

### 1. 注册 / 卸载右键菜单（免管理员权限）
- **图形界面方式**：运行 `HyperZip.exe` → 点击顶部 **⚙ 设置** → 点击 **注册右键菜单 + 文件关联** 或 **卸载右键菜单**。
- **静默命令行方式**：
  ```powershell
  # 注册右键菜单与文件关联（无窗口闪现）
  .\dist\HyperZip.exe --register-shell

  # 彻底卸载所有 HKCU 注册表项
  .\dist\HyperZip.exe --unregister-shell
  ```

### 2. 支持的右键菜单快捷命令
- **文件右键**：智能解压到此处 (`--smart-extract`)、解压到当前文件夹 (`--extract-here`)、解压到指定文件夹 (`--extract-to`)、快速压缩为 `.zip` (`--add-zip`)、极限压缩为 `.7z` (`--add-7z`)、添加到压缩包 (`--add-dialog`)、校验哈希 (`--hash`)、用 HyperZip 打开。
- **文件夹右键**：快速压缩为 `.zip`、极限压缩为 `.7z`、添加到压缩包...

---

## 💻 命令行 (`hzip`) 使用示例

```powershell
# 查看本机 CPU SIMD 指令集、P/E 大小核拓扑与支持的 24 种格式
hzip info

# 极速压缩（开启 Smart Store + 后台静音 E 核模式 + NDJSON 结构化进度输出）
hzip a backup.zip ./src ./assets --preset fast --smart-store=true --core-mode e-only --json

# 极限 7z 压缩（LZMA2 + 类型聚类固实 + AES-256 + 加密文件名 + 10% 恢复记录 + 500MB 分卷）
hzip a archive.7z ./project --preset ultra -p "MyPassword" --encrypt-headers --recovery 10 --split 500MB

# 零临时文件流式压缩与智能解压 .tar.zst
hzip a release.tar.zst ./src --threads 8
hzip x release.tar.zst -o ./out --smart

# 列出归档内容（支持指定编码防止中文/日文乱码）
hzip l legacy.zip --encoding gbk

# 完整性校验与安全防护审计（检测 Zip Slip / Zip Bomb / 损坏条目）
hzip t archive.zip

# 并发计算哈希并导出 / 校验 .sha256 清单
hzip hash file1.bin --export checksums.sha256 --algo sha256
hzip hash --verify checksums.sha256

# 生成、校验与使用 Reed-Solomon 恢复记录修复受损归档
hzip recover create backup.7z --redundancy 15
hzip recover verify backup.7z
hzip recover repair backup.7z

# 本地 Windows DPAPI 密码本管理
hzip vault add --label "常用密码" --password "secret123"
hzip vault list

# 运行内置性能基准测试（4000 个小文件并发压测与哈希吞吐测试）
hzip bench --small-files 4000
```

---

## 📊 实测指标参考

> 测试环境：Windows 11 x64，异构 12 核 (8P + 4E)，`AVX2 + AES-NI + PCLMULQDQ`

| 指标项 | 实测结果 |
| :--- | :--- |
| 单文件 GUI 体积 (`HyperZip.exe`) | **10.62 MB**（静态 CRT，零第三方 DLL，PE Subsystem = `WINDOWS_GUI`） |
| CLI 体积 (`hzip.exe`) / Shell DLL | **5.60 MB** / **0.32 MB** |
| 4,000 × 4KB 小文件 `.tar.zst` 零临时文件流式压缩 | **149 ms**（16.71 MB → 26.15 KB） |
| 32 MB 并发哈希吞吐 (`BLAKE3 + SHA-256 + CRC32`) | **1,502.5 MB/s** |
| 核心集成、安全盾、容错与畸形输入 Fuzz 测试 | **15 / 15 全部通过**（耗时 0.16s） |

---

## 📄 开源协议

本项目基于 MIT / Apache-2.0 双协议开源，欢迎提交 Issue 与 Pull Request。
