# 支持格式与智能策略

本文档说明 **HyperZip** 支持的 30 种归档/镜像格式、智能压缩与解压策略、编码识别、分卷直读、容错恢复，以及目前尚未完整支持的功能。

---

## 1. 支持的格式（30 种）

| 类别 | 支持扩展名 | 能力与特性说明 |
| :--- | :--- | :--- |
| **ZIP 容器（完整读写）** | `.zip` | 支持 Store / Deflate / Zstd / BZip2；未加密归档通过流式写入器直接输出（无逐条目临时 ZIP）；≤ 16 MiB 的 Deflate 文件使用 **libdeflate** 并行批压缩并与写盘重叠；≥ 16 MiB 的大文件支持 **pigz 式多线程 Deflate**（4 MiB 分块 + 32 KiB 字典延续，输出单个标准 Deflate 流）与 Zstd 分块并行压缩（默认开启，可用 `--no-zip-parallel` 关闭）；解压采用 `memmap2` + Rayon 并发直解（映射预读、< 64 KiB 小文件单次写入）并支持字节级实时进度；支持 AES-256 加密、归档注释与包内增删改（临时归档重建后原子替换原文件） |
| **7z 容器（完整读写）** | `.7z` | 支持原生多线程 LZMA2（内置 LZMA SDK 26.00，支持压缩中即时取消与固实块字节进度）/ LZMA / BZip2 / PPMd / Zstd；解压预建目录、≤ 1 MiB 小文件批量并发写盘；支持 AES-256 加密、文件名/头加密与包内增删改（解包到临时目录重建后原子替换原文件） |
| **复合零落盘流式（完整读写）** | `.tar`, `.tar.zst`/`.tzst`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2`, `.tar.br`/`.tbr`, `.tar.lz4`/`.tlz4` | 管道直连编解码，**全程零中间 `.tar` 临时文件落盘**；`.tar.gz` 使用 **pigz 式多线程 Gzip**（自适应 128 KiB–1 MiB 分块 + 32 KiB 字典延续，输出单个标准 Gzip 成员，预设级别 `fast`=3 / `balanced`=6 / `ultra`=9）；`.tar.zst` 在 `fast` / `balanced` / `ultra` 预设（未手动指定级别、输入 > 2 MiB）自动开启 Zstd 长距离匹配（LDM，窗口按输入大小自适应，上限 128 MiB）；解压时 ≤ 1 MiB 小文件批量并发写盘 |
| **单流压缩（完整读写）** | `.gz`, `.zst`, `.xz`, `.bz2`, `.lz4`, `.br` | 高速单文件流式压缩与解压（含 LZ4 Frame 与 Web Brotli）；`.gz` 采用上述并行 Gzip；`.zst` 在 `fast` / `balanced` / `ultra` 预设（未手动指定级别、输入 > 2 MiB）下开启自适应窗口的 LDM 长距离匹配 |
| **ZIP 容器格式（按扩展名/魔数直读）** | `.apk`, `.jar`, `.war`, `.epub`, `.docx`, `.xlsx`, `.pptx`, `.vsix`, `.whl`, `.nupkg`, `.xpi`, `.odt`, `.ods`, `.odp`, `.cbz`, `.crx`, `.xap`, `.kmz`, `.ipa` | 自动按 ZIP 打开与提取（含 `.z00`–`.z99` 分卷识别），不抢占系统默认打开方式 |
| **只读归档与安装包** | `.rar`/`.cbr` (含 RAR5 加密/固实/`.partN.rar`/`.r00`–`.r99` 多卷), `.cab`, `.lzh`/`.lha`, `.ar`/`.a`/`.lib`, `.deb`, `.cpio`, `.rpm`, `.msi`/`.msp`/`.mst`/`.cfb` (MSI `File`/`Directory`/`Component` 精确安装目录树 + 内嵌/外部 CAB；通用 CFB 回退视图), `.exe` (7z/RAR/ZIP SFX 自解压、**NSIS / Inno Setup 逐文件目录树还原**) | 支持直接浏览目录结构、解压提取、安全校验与内置轻量预览 |
| **只读系统镜像** | `.iso` (**UDF ECMA-167** + ISO 9660 + Joliet), `.wim`/`.esd`/`.swm`, `.dmg`, `.vhd`, `.vhdx` | 优先解析 UDF 以完整支持 Win10/11 及 >4GB 镜像，支持浏览、提取与轻量预览 |

> 扩展名别名同样会被识别：`.gzip`、`.zstd`、`.bzip2`、`.brotli`、`.tbz`、`.tar.zstd`；`.r00`–`.r99` 与 `.z00`–`.z99` 分别作为 RAR / ZIP 分卷后缀处理。

---

## 2. 智能压缩与解压策略

### 2.1 Smart Store（自动跳过已压缩文件）
压缩时通过以下三种方式判断是否直接用 `Store` 存储，避免对高熵数据做无效压缩：
1. **扩展名识别**：涵盖常见图片、音视频、压缩包及已压缩文档/字体（如 `.jpg`、`.png`、`.mp4`、`.zip`、`.pdf`、`.docx`、`.woff2`）。
2. **文件头魔数识别**：识别 JPEG、PNG、GIF、WebP、ZIP、7z、GZ、ZSTD、XZ、BZ2、RAR、LZ4、MKV/WebM、MP4/MOV、FLAC、OGG、MP3(ID3)、WOFF2。
3. **Shannon 信息熵检测**：采样文件前 4 KiB 数据，当样本长度 `>= 1024` 字节且信息熵 `> 7.88 bits/byte` 时自动直存。

### 2.2 类型聚类固实排序
创建 `.7z` 固实归档时，按文件类型分组排序，提高 LZMA2 字典的重复率：
1. 源代码（`.rs`, `.c`, `.cpp`, `.py`, `.js`, `.ts` 等）
2. 标记语言、配置与文本（`.txt`, `.md`, `.json`, `.toml`, `.yaml`, `.xml`, `.log` 等）
3. 可执行文件与原生二进制（`.exe`, `.dll`, `.lib`, `.obj`, `.wasm` 等）
4. 未压缩资产与数据库（`.bmp`, `.wav`, `.dds`, `.sqlite` 等）
5. 通用 / 未知文件
6. 已压缩媒体与归档（统一置于固实流末尾）

排序键依次为：**目录优先 → 类型分组 → 扩展名 → 文件名（不含目录）→ 完整路径**。按文件名排序一级会把分散在不同子目录中的同系列文件（如 `chunk.001`、`chunk.002`）排在一起，进一步提升固实字典命中率。

### 2.3 Smart Extract（智能解压）
解压前检查归档顶层结构，避免把散落文件直接铺满目标目录：
- **单一根目录或单文件**：直接解压至目标目录，避免生成多余的嵌套文件夹。
- **多个散落文件/目录**：自动创建 `<目标目录>/<归档主名>/` 子目录，并智能剥离 `.tar.zst`、`.tar.gz`、`.zip.001` 等复合后缀。

---

## 3. 跨平台防乱码与实用能力

- **编码自动嗅探与实时重解码**：自动识别历史归档中的 `UTF-8`、`GBK`、`GB18030`、`Shift-JIS`、`Big5`、`EUC-KR` 文件名；若遇极端编码冲突，可在 GUI 中一键手动切换编码并实时重解码。
- **免解压轻量预览**：无需写入明文临时文件——选中文件按 `Space`（空格）或双击（`←`/`→`/`↑`/`↓` 切换），支持代码语法高亮、JSON 格式化、Markdown、常见图片与二进制 Hex 视图。
- **一键哈希校验与国密签名**：多线程并发计算 `BLAKE3` / `SHA-256` / `SM3` / `CRC32`，支持导出与验证标准 `.sha256` / `.blake3` 校验清单；支持国密 **SM2 + SM3** 文件签名与验签（CLI `hzip sm2` 支持 `--key-file` / `HYPERZIP_SM2_SECRET_KEY` / `--secret-key-stdin` 安全读取私钥，GUI 校验弹窗内嵌操作区）。
- **本地加密密码本**：基于 Windows 系统级加密保存常用解压密码，打开加密归档时可静默自动尝试解锁。

---

## 4. 分卷、容错与数据恢复

- **分卷与免拼接直读**：支持 `100MB` / `500MB` / `2GB` / `4GB` / `FAT32` 或自定义大小分卷；打开多卷归档时透明串联直读，**无需预先手动合并**。
- **标准 PAR2 2.0 恢复集 (`.par2`)**：按切片生成 Reed-Solomon 恢复卷（`.par2` 索引 + `.volXX+YY.par2`），可从损坏或缺失中重建数据文件；CLI（`hzip par2 create` / `verify` / `repair`）与 GUI 的“完整性健康度”面板均支持。大样本（总输入 ≥ 256 MiB 且恢复块 ≥ 32）自动使用 **D3D12 GPU 计算着色器**加速恢复块生成与修复，显卡不可用或低于阈值时自动回退 CPU；可用 `hzip par2 create --no-gpu` 强制 CPU 路径。
- **损坏归档抢救**：
  - 提供 `strict`（严格报错）、`skip-corrupt`（跳过坏块）、`best-effort`（尽最大努力提取）三种容错策略；
  - 针对 `.zip` 中央目录损坏的极端情况，内置原始 `PK\x03\x04` 局部文件头扫描器，可直接抢救归档内未受损条目。

---

## 5. 尚未完整支持的功能与后续计划

以下功能在当前版本中支持尚不完整，计划在后续版本补齐：

| 模块 / 格式 | 当前状态 | 计划支持内容 |
| :--- | :--- | :--- |
| **`.wim` / `.esd` / `.swm`** | 已支持 `MSWIM\0\0\0` 文件头、SWM 分卷自动发现、查找表、`FLAG_METADATA` 真实目录树/UTF-16LE 文件名/时间戳还原，以及 **Raw / XPRESS / LZX / LZMS（含 solid block）** 解压与 `manifest.xml` 预览 | 持续补齐真实世界 Win10/11 `install.esd` 大镜像回归样本与跨分卷固实块边界测试 |
| **`.exe` 安装器（NSIS / Inno Setup）** | 已实现逐文件级目录树还原：NSIS 解析 `EW_EXTRACTFILE`/`SetOutPath` 脚本指令与 Unicode/ANSI 字符串表（支持固实/非固实 LZMA、Zlib、BZip2、Deflate）；Inno Setup 解析 `[Files]`/`[Dirs]` 表与数据块位置表（支持 Stored/Zlib/LZMA1/LZMA2/BZip2 载荷及校验和验证），支持浏览、预览、全量与按文件/目录选择性解压。非标准或无法解析的样本回退头块/原始载荷转储 | 密码加密的 Inno 安装包解压；外部 `.bin` 分卷在无基座文件时的手工拼卷 |
| **`.msi` 安装包进阶解析** | 解析 `File` / `Component` / `Directory` 表并结合 `Media` 序号区间，**按真实安装布局还原相对目录树**（`short\|long` 取长文件名、递归解析 `DefaultDir`、跳过 `TARGETDIR` 根标记）；File 主键精确映射内嵌（`#cab`）或同目录外部 CAB，使用原生 FDI 按 CAB 顺序高效解压，支持浏览、预览、完整与按目录选择性提取。无 MSI 表的通用 CFB 文件仍回退到 OLE / `[MSI-Contents]` 视图 | 补丁与变换处理（`.msp` / `.mst`）以及按组件条件 / Feature 状态过滤 |
| **`.iso` UDF 进阶兼容性** | 已实现纯 Rust **UDF（ECMA-167 / 1.02–2.60）** 只读解析（含 Type 2 Metadata 分区、多 extent、inline 文件及 ISO 9660/Joliet 回退） | 持续补齐真实世界 Win10/11 ISO、蓝光镜像及非常规 Extended Attributes / Allocation Extent 边界样本的兼容测试 |
| **`.rar` / RAR5 边界** | 只读支持 RAR4/RAR5（含加密包/加密文件名、固实流式落盘、`.partN.rar` / `.r00` 分卷发现与 `PasswordRequired`/`WrongPassword` 错误区分） | 维持只读（受官方协议许可限制不支持创建 `.rar`）；后续补齐大型多卷/固实加密 RAR5 自动化回归样本 |
| **`.dmg` / `.vhd` / `.vhdx`** | 基础容器段/分区表浏览与原始提取 | 后续计划支持 DMG 压缩块（zlib/bzip2/lzfse）按分区解压及 VHD/VHDX 内文件系统直读（NTFS/exFAT/FAT32） |