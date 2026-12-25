# 系统架构设计文档

本文档面向开发者与贡献者，介绍 **HyperZip** 的目录结构、Workspace 分层、源码模块映射、并发流水线、硬件调度、安全校验底层机制以及 Windows 10/11 原生外壳集成方式。

---

## 1. 目录结构与 Workspace 分层

```text
hyperZip/
├── .cargo/config.toml              # 国内 crates 镜像源 (rsproxy.cn) + Windows 静态 CRT 配置
├── assets/                         # 矢量源图标 (hyperzip.svg)、高清图 (hyperzip.png) 与多分辨率 .ico
├── crates/
│   ├── hyperzip-win/               # Windows 原生层：SIMD/大小核调度、DPAPI、NTFS 预分配、任务栏进度、虚拟拖拽、DWM 强调色、Shell 注册
│   ├── hyperzip-core/              # 核心引擎：30 种格式编解码、流水线调度、安全盾、编码嗅探、PAR2 恢复集、分卷、哈希、共享配置
│   ├── hyperzip-shell/             # Windows 11 IExplorerCommand 原生右键菜单 COM DLL
│   ├── hyperzip-cli/               # `hzip.exe` 命令行工具（人类可读输出 + NDJSON 结构化进度/JSON 结果）
│   └── hyperzip-gui/               # 桌面端 `hyperzip.exe`（egui / eframe 原生 GPU 界面，零 WebView）
├── .github/                        # `workflows/ci.yml`、`release.yml`、`fuzz.yml` + 贡献模板（Issue / PR）
├── docs/                           # 文档：`zh-cn/` 与 `en-us/`，各分 `user-guide/`（用户指南）与 `developer-guide/`（开发者指南）
├── fuzz/                           # `cargo-fuzz` 畸形输入模糊测试目标
├── packaging/                      # WiX MSI (`hyperzip.wxs`) 与 Winget (`hyperzip.winget.yaml`) 部署模板
└── scripts/                        # 自动化脚本：测试套件 (`automated_test_suite.mjs`)、对比基准 (`benchmarks.mjs`)
```

```mermaid
flowchart TD
    GUI["hyperzip-gui (HyperZip.exe)<br/>egui / eframe 原生 GPU 界面"]
    CLI["hyperzip-cli (hzip.exe)<br/>clap 命令行 + NDJSON"]
    SHELL["hyperzip-shell (hyperzip_shell.dll)<br/>Win11 IExplorerCommand COM"]
    CORE["hyperzip-core<br/>30 格式引擎 · 安全盾 · 共享配置/DPAPI"]
    WIN["hyperzip-win<br/>SIMD / P-E 核 · DPAPI · DWM 强调色 · 注册表"]

    GUI --> CORE
    GUI --> WIN
    CLI --> CORE
    CLI --> WIN
    SHELL --> WIN
    CORE --> WIN
```

---

## 2. 各 Crate 与核心源码模块职责

### `crates/hyperzip-win`（Windows 系统适配层）
- `cpu.rs`：运行时探测 `AVX-512` / `AVX2` / `SSE4.2` / `AES-NI` / `PCLMULQDQ` / `NEON`，读取 Windows 异构 P/E 核拓扑并通过 `GetSystemCpuSetInformation` + `SetThreadSelectedCpuSets` 绑定线程 CPU Set。
- `dpapi.rs`：基于 `CryptProtectData` / `CryptUnprotectData` 实现本地密码加密存储。
- `fs_io.rs`：基于 `SetFilePointerEx` + `SetEndOfFile` 的 NTFS 空间预分配写入（仅对 ≥ 64 KiB 文件预分配，先直接打开文件、仅在父目录不存在时回退 `create_dir_all`）、`open_sequential_read`（`FILE_FLAG_SEQUENTIAL_SCAN` 顺序预读提示）、`precreate_directories`（去重并按父目录优先批量预建目录）与 `prefetch_mmap_slice`（通过 `PrefetchVirtualMemory` 对 `memmap2` 归档做异步内核预读）。
- `gf16_gpu.rs`：D3D12 计算着色器加速 GF(2^16) 切片累加（PAR2 的 `R = M * D` 矩阵乘），以 4 位拆分系数表放入共享内存、每线程累加 16 行输出，并用双 GPU 槽位 ping-pong 重叠上传/计算/回读；不可用或出错时由调用方回退 CPU 路径。
- `taskbar.rs`：`ITaskbarList3` 任务栏进度条同步。
- `drag_drop.rs`：`IDataObject` + `CFSTR_FILEDESCRIPTORW` + `IStream` 虚拟文件流拖出。
- `clipboard.rs`：基于 `CF_HDROP` 的 Windows 系统剪贴板文件写入（`set_clipboard_files`）与读取（`read_clipboard_files`）。
- `shell_reg.rs`：免管理员 `HKCU` 右键菜单与文件关联注册/卸载。
- `shell_batch.rs`：资源管理器多选静态右键动词的跨进程批处理合并器。
- `theme.rs`：Windows 深浅色主题、DWM 系统强调色（`system_accent_color()` / `SystemThemeInfo::detect()`）与 DPI 查询。
- `motw.rs`：Mark of the Web（`:Zone.Identifier` NTFS ADS）读取、写入与解压继承。
- `av_scan.rs`：AMSI 内存缓冲区扫描（`amsi.dll` 模块、API 函数表与 `AmsiInitialize` 上下文通过 `OnceLock` 在进程级初始化一次并复用，每次扫描仅开关独立 Session）与 Windows Defender (`MpCmdRun.exe`) 查杀。
- `hello.rs`：运行时调用 `credui.dll` (`CredUIPromptForWindowsCredentialsW`) 实现 Windows Hello 生物识别/PIN 门禁。
- `power.rs`：任务队列完成后的延时关机 / 重启 / 休眠。
- `lzms.rs`：基于 Windows 系统原生 Compression API（`cabinet.dll`）的 LZMS 解压（供 `.wim` / `.esd` 使用）。
- `toast.rs`：通过短生命周期 PowerShell 调用 Windows Toast 通知（尽力而为，失败不阻塞工作线程）。

### `crates/hyperzip-core`（核心引擎层）
- `engine.rs` + `engine/`：`HyperEngine` 统一门面（`list` / `compress` / `extract` / `test` / `modify` / `repair`），子模块拆分为 `compress.rs`、`extract.rs`、`input.rs`、`modify.rs`。
- `formats/`（30 种格式后端与 `resolve_smart_extract_dir`）：
  - `zip_engine.rs` + `zip_engine/`：`.zip`（`zip_engine.rs` 保留共享辅助与公开入口重导出，`zip_engine/` 按列表、创建、解压、校验、修改、修复拆分子模块；含自定义 `memmap2` + Rayon 中央目录并发解压器，以及 `.apk`/`.jar`/`.epub`/`.docx`/`.vsix` 等容器识别）
    - **流式 ZIP 写入器（`ZipStreamWriter`）**：未加密归档直接按顺序写出 Local File Header 与已压缩原始载荷，并在内存中累积 Central Directory 后于 `finish` 一次性输出（无逐条目临时 ZIP、无 `raw_copy_file` 复制，支持 ZIP64 条目数与归档注释）；加密归档仍走 `ZipWriter` AES 流式路径。
    - **中小文件并行压缩（≤ 16 MiB）**：Deflate 条目使用 `libdeflater`（C libdeflate，AVX2/SSE 优化，线程局部复用压缩器）压缩为纯压缩载荷，目录项以 `ZipBatchOp::Dir` 随批携带而不触发中途冲刷；单批上限 **4096 个文件 / 32 MiB 原始字节**。Rayon 池并行压缩的同时，主线程按原始顺序写入 LFH 与载荷，实现“并行压缩 + 串行写盘”重叠。
    - **大文件多线程 Deflate（pigz 风格，≥ 16 MiB）**：未加密且启用大文件并行选项（`zip_mt_zstd`，默认开启）时，单文件切为 **4 MiB** 分块，每块以之前的末尾 **32 KiB** 作为预设字典并行压缩，非末块以字节对齐 `Sync` flush 收尾，拼接为**单个标准 Deflate 流**直接流式写入目标条目；Zstd 大文件则按 **8 MiB** 分块并行压缩为标准多帧流直接写入。
    - **并行解压优化**：`memmap2` 映射后先 `prefetch_mmap_slice` 异步预读；< 64 KiB 的小条目解码到单个有界缓冲区后一次写入（跳过预分配）；并行与流式解压均按字节级限流上报进度。
  - `sevenz_engine.rs`：`.7z`（原生 C `Lzma2Encoder` 多线程 LZMA2，通过 `CancelToken` 透传取消标志至 C 进度回调与管道读写，支持随时中止；固实流内嵌块级字节进度；解压前按文件头去重预建目录，≤ 1 MiB 小文件先入内存缓冲区再按批并发落盘）
  - `tar_stream.rs`：`.tar`、`.tar.{zst,gz,xz,bz2,br,lz4}` 及 `.gz`/`.zst`/`.xz`/`.bz2`/`.lz4`/`.br` 单流完整读写
    - **并行 Gzip（`ParallelGzipWriter`）**：pigz 风格多线程 Gzip，按输入大小自适应 **128 KiB–1 MiB** 分块（目标为每工作线程约 3 块），每块以上一块末尾 **32 KiB** 为预设字典并行压缩、非末块以字节对齐 `Sync` flush 收尾，输出**单个标准 Gzip 成员**（单流 CRC32 与 ISIZE 在末尾统一写入）。
    - **预设级别**：`.gz` / `.tar.gz` 为 `fast`=3、`balanced`=6、`ultra`=9；`.zst` / `.tar.zst` 为 `fast`=1、`balanced`=9、`ultra`=19（其余格式 3/9/19，`custom` 默认 6）。
    - **Zstd LDM**：`fast` / `balanced` / `ultra` 预设且未显式指定级别、输入 > 2 MiB 时开启长距离匹配，窗口取覆盖输入大小的最小 2 的幂（`window_log` 21–27，上限 128 MiB）。
    - 解压同样采用 ≤ 1 MiB 小文件缓冲批量并发写盘。
  - `readonly_archives.rs`：`.rar` (含 RAR5 加密/固实/`.partN.rar` 多卷)、`.cab`、`.lzh`/`.lha`、`.ar`、`.deb`、`.cpio`、`.rpm`
  - `readonly_images.rs` + `wim.rs`：`.iso` (UDF + ISO 9660 + Joliet)、`.wim`/`.esd`/`.swm`（含 Raw/XPRESS/LZX/LZMS）、`.dmg`、`.vhd`、`.vhdx`
  - `udf.rs`：纯 Rust **UDF (ECMA-167 / 1.02–2.60)** 只读文件系统解析（供 `.iso` 优先调用）
  - `installer.rs` + `msi.rs` + `msi/` + `nsis_tree.rs` + `inno_tree.rs`：`.msi` 基于 `File`/`Component`/`Directory` 的精确安装目录树 + 原生 FDI CAB 顺序解压（无 MSI 表时回退通用 OLE CFB / `[MSI-Contents]` 视图），`.msp`/`.mst`/`.cfb`（OLE 复合文档 + 内嵌 CAB 自动展开）与 `.exe`（7z/RAR/ZIP SFX 及 NSIS / Inno Setup 逐文件目录树还原）只读拆包
- `batch.rs`：批量压缩、批量解压与批量转换核心调度。
- `scheduler.rs`：绑定 P/E 核的 Rayon 线程池、四级有界无锁流水线，以及小文件并发落盘批处理（`flush_buffered_writes`：单文件 ≤ **1 MiB** 先入内存缓冲，按 **512 个文件或 8 MiB** 触发一批，在线程池上并发 `CreateFile` + 预分配 + 写入）。
- `smart.rs`：Smart Store（扩展名/魔数/Shannon 熵）与固实聚类排序（排序键依次为：目录优先 → 类型簇 → 扩展名 → **文件名（不含目录）** → 完整路径；按文件名这一级使跨目录的 `chunk.001`/`chunk.002` 等相似基名文件相邻）。
- `security.rs`：Zip Slip / ADS / 保留设备名 / 符号链接逃逸 / Zip Bomb 熔断器、RTLO 与双重扩展名/高危脚本风险检测、隐私模式系统残留文件过滤。
- `password.rs`：基于 `OsRng` 的高熵随机密码生成器与离线弱口令/熵值评估。
- `sm2_sign.rs`：国密 SM2（GM/T 0003-2012）+ SM3 密钥生成、文件签名与验签。
- `par2.rs` + `par2/`：标准 PAR2 2.0 恢复集（切片级 Reed-Solomon，`.par2` 索引 + `.volXX+YY.par2` 恢复卷）生成、校验与修复（拆分 `gf.rs`、`md5.rs`、`packet.rs`、`parse.rs`、`create.rs`、`verify.rs`、`repair.rs`）。恢复块生成与修复的 RHS 累加/求解可走 D3D12 GPU 路径（`hyperzip_win::gf16_gpu`，需满足总量 ≥ 256 MiB、恢复块数 ≥ 32 与工作量阈值，`Par2CreateOptions::use_gpu` 控制创建，失败自动回退 CPU），并上报 `par2-create` / `par2-repair` 进度事件（GPU 步骤带 `(GPU)` 后缀）。
- `split.rs`：分卷切分与 `MultiVolumeReader` 免拼接直读。
- `encoding.rs`：`chardetng` + `encoding_rs` 编码嗅探与实时重解码。
- `hash.rs`：多线程 `BLAKE3` / `SHA-256` / `CRC32` 与清单导出校验。
- `vault.rs`：基于 DPAPI 的本地密码本。
- `config.rs`：共享配置 `HyperConfig`（`hyperzip.json`）、`Language`、`ThemeMode`、自定义右键菜单项（`ShellCustomItem` / `BuiltinShellItemOverride`）与便携模式探测。
- `content_search.rs`：GUI 与 CLI 共享的流式全文搜索辅助（文本候选白名单、有界条目读取、行号与命中片段匹配）。
- `diff.rs`：归档逐条目对比（`added` / `removed` / `modified` / `size-changed` / `identical`）与增量补丁归档生成（CLI `diff` / `patch`）。
- `health.rs`：打开归档后的后台完整性健康度扫描（CRC32 + 全量 BLAKE3，不落盘），并检测同目录是否已有 `.par2` 恢复集。
- `progress.rs`：超大单文件流式进度限流上报（默认 100 ms 一次），`CancelToken::flag()` 共享取消标志；字节级限流进度同样覆盖 ZIP 并行压缩/解压批次与 7z 固实块读取。
- `theme.rs`：Material Design 3 色板生成、对比度计算等共享主题数学（GUI 与预设共用）。

### `crates/hyperzip-shell` & `crates/hyperzip-cli`
- `hyperzip-shell`：纯 Rust `windows-rs` 实现的 Windows 11 一级右键菜单 COM 扩展。
- `hyperzip-cli`：`hzip.exe` 命令行入口（`cli/` 参数定义、`commands/` 各子命令实现、`bench.rs` 格式/级别对比基准与报告导出），覆盖压缩/解压/列表/校验/重命名/注释、批量处理、哈希清单、国密 SM2 签名、PAR2、分卷、密码本、模板、归档对比/增量补丁/只读转封装，并提供 `--json` NDJSON 进度输出。`hyperzip-cli` 与 `hyperzip-gui` 均以 `mimalloc` 作为全局分配器（`#[global_allocator]`）。

### `crates/hyperzip-gui`（桌面端 — 独立无黑框 GUI）
分为状态逻辑（`src/app/`）和界面（`src/ui/`）两部分，方便维护和自定义 UI：
- `src/app/`（状态与逻辑层）：
  - `app/mod.rs` + `app/state.rs` + `app/launch.rs` + `app/lifecycle.rs` + `app/appearance.rs` + `app/clipboard.rs` + `app/vault.rs`：状态结构、`LaunchAction` 分发、生命周期、外观/材质同步、剪贴板、密码本与 `eframe::App::update` 入口。
  - `app/worker.rs` + `app/worker/`：后台任务调度；`worker.rs` 保留路径/筛选/排序辅助函数，`app/worker/` 按浏览、解压、压缩、维护、剪贴板、搜索、预览、事件轮询拆分。
  - `app/queue.rs`：后台批处理任务队列（压缩/解压排队、并发上限、速度限制与完成通知/自动关机）；任务启动时立即投递 `stage = "prepare"` 初始进度事件，避免首个文件扫描阶段无进度反馈。
  - `src/filter.rs`（由 `lib.rs` 导出，`app/mod.rs` 引入）：Everything 风格高速筛选器（支持空格 AND、`|` OR、`!`/`-` 排除、`*`/`?` 通配符、引号短语、`ext:`、`file:`/`folder:`、`size:`/`pisize:`、`dm:`/`dc:`/`da:`、`path:` 及正则模式）。
  - `app/helpers.rs`：路径去重计算、Explorer 定位与字节格式化。
- `src/ui/`（独立 UI 层）：
  - `ui/mod.rs` + `main_window.rs`（`main_window/` 子模块） / `toolbar.rs` / `panels.rs` / `adv_search.rs` / `batch_convert.rs` / `browser_actions.rs`：主窗口布局、工具栏、状态面板、高级搜索、批量转换与浏览器交互方法。
  - `ui/dialogs.rs` + `ui/dialogs/`：模态对话框入口与各职责子模块（通用弹窗、压缩、哈希、恢复、密码本、设置及 `settings/` 子模块、密码提示、操作确认与外壳集成）；压缩对话框的密码输入行按可用宽度自适应（窄宽度下生成按钮换行），显示/隐藏眼睛按钮内联绘制并带悬停高亮。
  - `ui/quick_task.rs`：资源管理器右键快捷任务的紧凑进度窗。
  - `ui/table.rs`：O(1) 百万级条目虚拟滚动表格（含关键字/正则实时筛选与 100 万条目压测入口）。
  - `ui/preview.rs` + `ui/preview/`：内置轻量预览器（`syntect` 代码高亮、JSON、Markdown、图片、Hex）。
  - `ui/queue_panel.rs`：批处理任务队列面板（进度、取消、重排与并行设置）；运行中任务始终显示进度条，并在信息行展示百分比、已处理/总字节、速度、当前文件名与已耗时（`mm:ss`），取消/移除操作延迟到列表绘制结束后统一执行。
  - `ui/fonts.rs`：系统中文字体与 UI 字体加载。
  - `ui/i18n.rs` + `ui/i18n/`：零依赖强类型 `Msg` 定义与分发，各语言词典拆分为 `zh_cn.rs`、`en_us.rs`、`ja_jp.rs`。
  - `ui/theme.rs` + `ui/theme/`：Material 3 视觉主题 Token（深浅色表面层级、圆角与间距）、9 套兼容预设强调色种子与 Mica / Mica Alt / Acrylic 原生窗口材质（详见 [`themes.md`](../user-guide/themes.md)）。

---

## 3. 四级有界无锁流水线与硬件调度

`crates/hyperzip-core/src/scheduler.rs` 使用容量为 **64** 的有界 `crossbeam-channel` 串联各阶段，严格控制并发峰值内存：

```mermaid
flowchart LR
    S1["1. Producer<br/>零拷贝读取 / 任务投递"] --> S2["2-3. Hybrid Rayon Pool<br/>并行解码 + SIMD 哈希 (BLAKE3/CRC32)"]
    S2 --> S4["4. Preallocated Writer<br/>NTFS SetEndOfFile 顺序写入"]
```

- **SIMD 加速**：根据运行时探测结果自动启用 `AVX-512` / `AVX2` / `SSE4.2` / `AES-NI` / `PCLMULQDQ` / `NEON`，加速 `blake3`、`crc32fast`、`zlib-rs` 与 `zstd` 运算。
- **P/E 核绑定**：线程池在 `start_handler` 中按 `CoreMode`（`all` / `p-only` / `e-only`）绑定当前线程的 CPU Set，让 `e-only` 后台模式尽量不占用性能核。
- **编译期与内存分配优化**：Release profile 使用 `lto = "fat"` + `codegen-units = 1` + `panic = "abort"`；GUI 与 CLI 采用 `mimalloc` 全局分配器降低多线程小块分配开销。

---

## 4. 安全校验

`crates/hyperzip-core/src/security.rs` 主要包含三层检查：

1. **路径与链接校验（`sanitize_archive_path` / `validate_symlink_target`）**
   - 拦截空路径、NUL 与 ASCII 控制字符、前导 `/` 与 UNC 路径、Windows 盘符前缀（如 `C:/`）、`..` 路径穿越。
   - 拦截 NTFS 备用数据流（`:`）与 Windows 保留设备名（`CON`、`PRN`、`AUX`、`NUL`、`COM1-9`、`LPT1-9`）。
   - 限制目录嵌套深度（默认 `64`），并模拟解析符号链接防止逃逸目标根目录。
2. **流式解压炸弹熔断（`ZipBombGuard`）**
   - 校验单文件大小上限（默认 `20 GiB`）、累计解压大小上限（默认 `50 GiB`）、最大条目数（默认 `2,000,000`）。
   - 当解压字节达到 `10 MiB` 后，实时检查压缩比（默认阈值 `100.0x`），越界立即中止。
3. **下载溯源、恶意扫描与隐私处理（详见 [`security-privacy.md`](../user-guide/security-privacy.md)）**
   - MotW `:Zone.Identifier` ADS 透传继承（通过 Rayon 并行写入已解压文件），保持 SmartScreen 与 Office 受保护视图有效。
   - RTLO 双向反转字符（`U+202E` 等）转义高亮、默认硬拦截（`block_rtlo_names = true`），以及双重扩展名与高危脚本风险确认对话框。
   - 可选 Windows Defender (`MpCmdRun.exe`) 解压前查杀与 AMSI 内存流式扫描（AMSI 上下文进程级缓存复用）。
   - 隐私擦除打包（过滤 OS 残留文件 + 剥离时间戳/ACL/UID/GID）、Windows Hello 密码本门禁。

---

## 5. 资源管理器多选右键批处理合并

当用户在资源管理器选中多个文件并点击静态注册表右键命令时，Explorer 会为每个文件并发启动一个 `HyperZip.exe` 进程。`crates/hyperzip-win/src/shell_batch.rs` 通过以下机制将其合并为单个压缩任务：

1. 按动作类型获取 Windows Named Mutex（`Local\HyperZip_ShellBatch_<action>`）。
2. 首个进程成为 **Leader**，创建临时队列文件并打开 **650 ms** 滑动静默窗口（最长等待 6000 ms）。
3. 随后到达的进程成为 **Follower**，追加路径到队列后立即静默退出。
4. 窗口结束后 Leader 读取全部去重路径、删除队列文件，一次性执行压缩。
5. 若调用来自 Win11 `hyperzip_shell.dll` COM 扩展（已通过 `IShellItemArray` 一次性传入多个路径），则直接跳过等待窗口。