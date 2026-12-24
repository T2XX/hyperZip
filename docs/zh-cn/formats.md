# 支持格式与智能策略

本文档说明 **HyperZip** 支持的 30 种归档/镜像格式、智能压缩与解压策略、编码识别、分卷直读、容错恢复，以及目前尚未完整支持的功能。

---

## 1. 支持的格式（30 种）

| 类别 | 支持扩展名 | 能力与特性说明 |
| :--- | :--- | :--- |
| **ZIP 容器（完整读写）** | `.zip` | 支持 Store / Deflate (`zlib-rs`) / Zstd / BZip2；支持 AES-256 加密、归档注释与包内增删改（临时归档重建后原子替换原文件） |
| **7z 容器（完整读写）** | `.7z` | 支持多线程 LZMA2 / LZMA / BZip2 / PPMd / Zstd；支持 AES-256 加密、文件名/头加密与包内增删改（解包到临时目录重建后原子替换原文件） |
| **复合零落盘流式（完整读写）** | `.tar`, `.tar.zst`/`.tzst`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2`, `.tar.br`/`.tbr` | 管道直连编解码，**全程零中间 `.tar` 临时文件落盘** |
| **单流压缩（完整读写）** | `.gz`, `.zst`, `.xz`, `.bz2`, `.lz4`, `.br` | 高速单文件流式压缩与解压（含 LZ4 Frame 与 Web Brotli） |
| **ZIP 容器格式（按扩展名/魔数直读）** | `.apk`, `.jar`, `.war`, `.epub`, `.docx`, `.xlsx`, `.pptx`, `.vsix`, `.whl`, `.nupkg`, `.xpi`, `.odt`, `.ods`, `.odp`, `.cbz`, `.crx`, `.xap`, `.kmz`, `.ipa` | 自动按 ZIP 打开与提取（含 `.z00`–`.z99` 分卷识别），不抢占系统默认打开方式 |
| **只读归档与安装包** | `.rar`/`.cbr` (含 RAR5 加密/固实/`.partN.rar`/`.r00`–`.r99` 多卷), `.cab`, `.lzh`/`.lha`, `.ar`/`.a`/`.lib`, `.deb`, `.cpio`, `.rpm`, `.msi`/`.msp`/`.mst`/`.cfb` (OLE + 内嵌 CAB + `[MSI-Contents]` 目录树还原), `.exe` (7z/RAR/ZIP SFX 自解压、**NSIS `NullsoftInst`、Inno Setup `zlb\x1a`**) | 支持直接浏览目录结构、解压提取、安全校验与内置轻量预览 |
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

### 2.3 Smart Extract（智能解压）
解压前检查归档顶层结构，避免把散落文件直接铺满目标目录：
- **单一根目录或单文件**：直接解压至目标目录，避免生成多余的嵌套文件夹。
- **多个散落文件/目录**：自动创建 `<目标目录>/<归档主名>/` 子目录，并智能剥离 `.tar.zst`、`.tar.gz`、`.zip.001` 等复合后缀。

---

## 3. 跨平台防乱码与实用能力

- **编码自动嗅探与实时重解码**：自动识别历史归档中的 `UTF-8`、`GBK`、`GB18030`、`Shift-JIS`、`Big5`、`EUC-KR` 文件名；若遇极端编码冲突，可在 GUI 中一键手动切换编码并实时重解码。
- **免解压轻量预览**：无需写入明文临时文件——选中文件按 `Space`（空格）或双击（`←`/`→`/`↑`/`↓` 切换），支持代码语法高亮、JSON 格式化、Markdown、常见图片与二进制 Hex 视图。
- **一键哈希校验**：多线程并发计算 `BLAKE3` / `SHA-256` / `CRC32`，支持导出与验证标准 `.sha256` / `.blake3` 校验清单。
- **本地加密密码本**：基于 Windows 系统级加密保存常用解压密码，打开加密归档时可静默自动尝试解锁。

---

## 4. 分卷、容错与数据恢复

- **分卷与免拼接直读**：支持 `100MB` / `500MB` / `2GB` / `4GB` / `FAT32` 或自定义大小分卷；打开多卷归档时透明串联直读，**无需预先手动合并**。
- **标准 PAR2 2.0 恢复集 (`.par2`)**：按切片生成 Reed-Solomon 恢复卷（`.par2` 索引 + `.volXX+YY.par2`），可从损坏或缺失中重建数据文件；CLI（`hzip par2 create` / `verify` / `repair`）与 GUI 的“完整性健康度”面板均支持。
- **损坏归档抢救**：
  - 提供 `strict`（严格报错）、`skip-corrupt`（跳过坏块）、`best-effort`（尽最大努力提取）三种容错策略；
  - 针对 `.zip` 中央目录损坏的极端情况，内置原始 `PK\x03\x04` 局部文件头扫描器，可直接抢救归档内未受损条目。

---

## 5. 尚未完整支持的功能与后续计划

以下功能在当前版本中支持尚不完整，计划在后续版本补齐：

| 模块 / 格式 | 当前状态 | 计划支持内容 |
| :--- | :--- | :--- |
| **`.wim` / `.esd` / `.swm`** | 仅解析 `MSWIM\0\0\0` 文件头与查找表，输出原始资源块（`.bin`）及 manifest | 接入 **`XPRESS` / `LZX` / `LZMS`（`.esd` 固实压缩）解码器**，并解析 Metadata / XML 还原真实目录树与文件名（支持直接提取 Win10/11 `install.esd`） |
| **`.exe` 安装器（NSIS / Inno Setup）** | 已支持 NSIS (`NullsoftInst`) 与 Inno Setup (`zlb\x1a` + `Inno Setup Setup Data`) 签名识别，自动解压内嵌 zlib 头块（脚本/字符串可浏览）并转储压缩载荷；逐文件级目录树重建仍为实验性 | 后续补齐 NSIS/Inno 内部文件表逐条目还原（真实文件名与安装路径） |
| **`.msi` 安装包进阶解析** | 支持 OLE 复合文档（CFB）流列表/提取、MSI 压缩流名解码及内嵌 `MSCF` CAB 自动展开；**已通过内嵌 CAB 还原 `[MSI-Contents]/<cab>/<真实路径>` 虚拟目录树**（含 `bin/app.exe`、`doc/readme.txt` 等真实安装文件名） | 后续补齐 MSI `File` / `Directory` / `Component` 表的精确映射（按真实安装目录布局还原，而非仅按 CAB 原始路径） |
| **`.iso` UDF 进阶兼容性** | 已实现纯 Rust **UDF（ECMA-167 / 1.02–2.60）** 只读解析（含 Type 2 Metadata 分区、多 extent、inline 文件及 ISO 9660/Joliet 回退） | 持续补齐真实世界 Win10/11 ISO、蓝光镜像及非常规 Extended Attributes / Allocation Extent 边界样本的兼容测试 |
| **`.rar` / RAR5 边界** | 只读支持 RAR4/RAR5（含加密包/加密文件名、固实流式落盘、`.partN.rar` / `.r00` 分卷发现与 `PasswordRequired`/`WrongPassword` 错误区分） | 维持只读（受官方协议许可限制不支持创建 `.rar`）；后续补齐大型多卷/固实加密 RAR5 自动化回归样本 |
| **`.dmg` / `.vhd` / `.vhdx`** | 基础容器段/分区表浏览与原始提取 | 后续计划支持 DMG 压缩块（zlib/bzip2/lzfse）按分区解压及 VHD/VHDX 内文件系统直读（NTFS/exFAT/FAT32） |