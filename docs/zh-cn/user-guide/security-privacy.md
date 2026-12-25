# 安全与隐私

本文档介绍 **HyperZip** 的安全与隐私功能：下载溯源标记、伪装文件名识别、隐私打包、密码本解锁、强密码生成。

---

## 1. 解压前的安全检查

### 1.1 MotW（Mark of the Web）安全标记继承
Windows 浏览器下载的压缩包会自动附带 NTFS 备用数据流 `:Zone.Identifier`（通常包含 `ZoneId=3`）。若解压工具丢失该标记，Windows SmartScreen 与 Office 受保护视图会被绕过。

- **默认行为**：`propagate_motw` 默认为 `true`。解压时 HyperZip 读取源压缩包的 `:Zone.Identifier` 并透传写入解压出的每一个文件（通过 Rayon 多线程并发写入 ADS，大量小文件场景开销更低）。
- **降级保护**：在 FAT32 / exFAT 等不支持 NTFS ADS 的卷上自动跳过，不会中断正常解压。
- **告警提示**：当源压缩包来自 Internet (`ZoneId=3`) 或受限站点 (`ZoneId=4`) 时，解压报告 `warnings` 会记录已透传的文件数量。
- **CLI 控制**：如需显式关闭，可使用 `hzip x archive.zip --no-motw`。

### 1.2 RTLO 伪装字符与双重扩展名/高危脚本提醒
HyperZip 在列出与预览归档条目时，通过 `inspect_entry_risk` 检查以下特征：

| 风险等级 | 类型 | 典型示例 | 处理方式 |
| :--- | :--- | :--- | :--- |
| **Critical（严重）** | RTLO 双向反转字符伪装 | `发票\u{202E}gpj.exe`（视觉上显示为 `发票exe.jpg`） | 列表标红 + 将不可见控制符转义显示为 `[U+202E]`；`block_rtlo_names` 默认开启，解压直接拦截（CLI 可用 `--no-block-rtlo` 关闭） |
| **Critical（严重）** | 双重扩展名伪装 | `salary.pdf.exe`、`report.docx.scr` | 列表标红 + 悬停风险提示 |
| **Critical（严重）** | 快捷方式 / Shell 链接 | `.lnk`、`.pif`、`.url`、`.scf` | 列表标红 + 双击弹出强风险确认框 |
| **Warning（警告）** | 可执行程序 / 安装包 | `.exe`、`.scr`、`.msi`、`.dll`、`.cpl`、`.jar` | 列表琥珀色高亮 + 双击强风险确认框 |
| **Warning（警告）** | 高危脚本 | `.ps1`、`.vbs`、`.vbe`、`.js`、`.bat`、`.cmd`、`.hta`、`.reg` | 列表琥珀色高亮 + 双击强风险确认框 |

> **支持检测的双向控制字符**：`U+202A`–`U+202E`、`U+2066`–`U+2069`、`U+200E`、`U+200F`、`U+061C`。

### 1.3 Windows Defender 与 AMSI 联动扫描
HyperZip 通过运行时动态加载（`LoadLibraryW`）接入 Windows 原生反恶意软件能力，无额外编译/运行期硬依赖：

- **Windows Defender 解压前查杀（`defender_scan_before_extract` / `--defender-scan`）**
  - 自动定位 `%ProgramFiles%\Windows Defender\MpCmdRun.exe`（及 `ProgramData\Microsoft\Windows Defender\Platform` 最新版本）。
  - 执行 `MpCmdRun.exe -Scan -ScanType 3 -File <archive> -DisableRemediation`，仅报告威胁并中止解压，不会静默删除用户的原始压缩包。
- **Windows AMSI 内存流式扫描（`amsi_scan_enabled` / `--amsi-scan`）**
  - 动态加载 `amsi.dll`；模块句柄、导出函数表与 `AmsiInitialize` 上下文在进程内初始化一次并缓存复用，每次扫描仅创建/关闭独立会话（Session）后调用 `AmsiScanBuffer`，避免逐文件重复加载 DLL 与初始化上下文的开销。
  - 对 ≤ 16 MiB 的解压文件缓冲区进行扫描；若检测到威胁，立即删除该落地文件并返回 `ThreatDetected` 错误。

---

## 2. 隐私保护

### 2.1 隐私模式打包（Privacy / Clean Mode）
打包发给他人时，可启用**隐私模式**（GUI 压缩对话框勾选或 CLI 传入 `--privacy`）：

- **自动过滤系统残留文件**：
  - `.DS_Store`、`Thumbs.db`、`desktop.ini`、`ehthumbs.db`、`ehthumbs_vista.db`、`Icon\r`
  - macOS 资源分叉文件 `._*` 与 `__MACOSX/` 目录
- **剥离本地时间戳与权限元数据**：
  - **ZIP**：修改时间归零为 DOS 默认基准时间，权限规范化为 `0o644` / `0o755`。
  - **TAR / `.tar.*`**：`mtime=0`、`uid=0`、`gid=0`、清空 `username`/`groupname`，权限规范化为 `0o644` / `0o755`。
  - **7z**：移除 `last_modified_date`、`creation_date`、`access_date` 与 `windows_attributes`。

### 2.2 内存解密预览
内置预览器通过 `HyperEngine::read_entry_bytes` 直接在内存中解密读取条目内容，不在 `%TEMP%` 目录生成明文临时文件。

### 2.3 压缩后删除原文件
加密打包并勾选 **“完成后删除源文件”**（`delete_sources_after_compress` / `--delete-sources`）时，打包成功后会普通删除源文件/目录（不做多遍覆写，删除后不可通过回收站恢复，请谨慎勾选）。

---

## 3. 密码本与强密码生成

### 3.1 Windows Hello 生物识别 / PIN 解锁密码本
在本地 DPAPI 绑定的基础上，可开启 **`require_windows_hello_for_vault`** 作为二次解锁门槛：
- 调用 Windows 原生 `credui.dll` (`CredUIPromptForWindowsCredentialsW`) 唤起指纹、人脸或 PIN 验证窗口；
- 启用后每次启动应用时密码本默认处于锁定状态；验证通过前不会加载或展示已保存条目；
- 锁定状态下不会被自动尝试使用（GUI / CLI 均生效），CLI 的 `hzip vault` 与 `pw gen --save-label` 也会先要求身份验证；
- 取消勾选以关闭 Windows Hello 保护时同样必须先通过身份验证，避免直接绕过锁屏；
- 返回的凭据缓冲区在使用后立即清零并释放。

### 3.2 内置强密码生成与实时弱口令提示
- **实时评估（`evaluate_password_strength`）**：离线计算密码熵值（bits）、字符集多样性与 0–100 分等级（极弱 / 较弱 / 一般 / 强 / 极强），检测内置常见弱口令/泄露字典、连续重复字符（如 `aaa`）与顺序字符（如 `abcd` / `1234`）。
- **高熵生成（`generate_strong_password`）**：基于操作系统密码学安全随机源（`OsRng`）与拒绝采样（无模偏）生成随机密码，返回值以 `Zeroizing<String>` 托管，默认排除易混淆字符（`O`/`0`/`I`/`l`/`1`）。
- **GUI 体验**：打包对话框提供强度进度条、风险提示、一键生成（自动复制到剪贴板）及“同步存入密码本”选项。

---

## 4. 相关配置字段（`hyperzip.json`）

| 字段 | 所属结构 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| `security.propagate_motw` | `SecurityPolicy` | `true` | 解压时继承 `:Zone.Identifier` |
| `security.warn_dangerous_extensions` | `SecurityPolicy` | `true` | 危险扩展名警告（高亮 RTLO、双重扩展名、可执行/脚本/快捷方式）；关闭后仅保留 RTLO 双向字符伪装检测 |
| `security.only_show_critical_risks` | `SecurityPolicy` | `false` | 仅显示严重风险（隐藏可执行程序/脚本等警告级条目） |
| `security.block_rtlo_names` | `SecurityPolicy` | `true` | 解压时拦截含 RTLO 的文件（可用 `--no-block-rtlo` 或配置关闭） |
| `security.amsi_scan_enabled` | `SecurityPolicy` | `false` | 启用 Windows AMSI 内存扫描 |
| `security.defender_scan_before_extract` | `SecurityPolicy` | `false` | 解压前调用 Defender (`MpCmdRun.exe`) 查杀 |
| `security.skip_defender_protection` | `SecurityPolicy` | `false` | 已启用 Defender 查杀时仍跳过自定义扫描（应对打包/自解压包误报，等价 CLI `--no-defender`） |
| `security.max_compression_ratio` | `SecurityPolicy` | `100.0` | Zip Bomb 单文件解压比熔断阈值 |
| `security.ratio_check_min_bytes` | `SecurityPolicy` | `10 MiB` | 触发压缩比检查的最小解压字节数（避免极小全零文件误报） |
| `security.max_total_extracted_bytes` | `SecurityPolicy` | `50 GiB` | 单次解压累计字节上限 |
| `security.max_single_file_bytes` | `SecurityPolicy` | `20 GiB` | 单文件解压大小上限 |
| `security.max_entry_count` | `SecurityPolicy` | `2,000,000` | 最大条目数 |
| `security.max_nesting_depth` | `SecurityPolicy` | `64` | 目录嵌套深度上限 |
| `security.block_symlink_escape` | `SecurityPolicy` | `true` | 拦截指向目标根目录之外的符号/硬链接 |
| `security.block_ntfs_ads` | `SecurityPolicy` | `true` | 拦截 NTFS 备用数据流（`file.txt:hidden`） |
| `security.trusted_archives` | `SecurityPolicy` | `[]` | 已显式信任的归档绝对路径列表（会话内跳过强风险确认框） |
| `require_windows_hello_for_vault` | `HyperConfig` | `false` | 查看/管理密码本需要 Windows Hello 验证 |
| `auto_try_vault` | `HyperConfig` | `true` | 打开/解压加密归档时自动尝试 DPAPI 密码本 |
| `delete_archive_after_extract` | `HyperConfig` | `false` | 解压完成后自动删除源压缩包 |
| `ui_scale` | `HyperConfig` | `1.0` | 全局界面缩放倍率（`0.75`–`1.75`） |
| `color_mode` | `HyperConfig` | `"auto"` | 外观明暗偏好（`"auto"` / `"light"` / `"dark"`） |
| `language` | `HyperConfig` | `zh-cn` | 界面语言（内置 `zh-cn` / `en-us` / `ja-jp`，无外部语言包导入） |
| `shell_custom_items` | `HyperConfig` | `[]` | 用户自定义资源管理器右键菜单项列表 |
| `shell_builtin_overrides` | `HyperConfig` | `[]` | 内置右键菜单动词的启用状态、排序与二级子菜单分组覆写 |
