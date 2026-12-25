# `hzip` 命令行参考手册

`hzip.exe` 是随 **HyperZip** 提供的命令行工具，适合脚本自动化、CI/CD 与批量归档处理。

> 提示：完整选项及默认值可随时通过 `hzip --help` 或 `hzip <子命令> --help` 查看。子命令同时提供 ouch 风格别名：`a`（`add` / `compress`）、`x`（`extract`）、`l`（`list`）、`t`（`test`）、`d`（`delete`）。
> 全局参数：`--json`（进度事件以 NDJSON 逐行输出，最终结果以 JSON 输出）、`-j` / `--threads <N>`（工作线程数）、`--core-mode <all|p-only|e-only>`（CPU 大小核调度模式）均适用于全部子命令。

---

## 1. 查看硬件环境与支持格式（`hzip info`）

```powershell
hzip info
```

输出本机 CPU SIMD 指令集、异构 P/E 大小核拓扑以及全部 30 种支持格式（含读写能力、流式复合与加密支持标记）。

---

## 2. 压缩归档（`hzip a`）

```powershell
# 极速压缩为 ZIP（开启 Smart Store + 后台静音 E 核模式 + NDJSON 结构化进度）
hzip a backup.zip ./src ./assets --preset fast --smart-store=true --core-mode e-only --json

# 极限压缩为 7z（LZMA2 + 类型聚类固实 + AES-256 + 加密文件名 + 10% 恢复记录 + 500MB 分卷）
hzip a archive.7z ./project --preset ultra -p "MyPassword" --encrypt-headers --recovery 10 --split 500MB

# 零临时文件流式压缩为 .tar.zst
hzip a release.tar.zst ./src --threads 8

# 以 Zstd 显式编码并附带归档注释（追加进已有归档需 -u/--update）
hzip a out.zip ./src --codec zstd --level 12 --comment "build $(date)"
hzip a out.zip ./extra -u --codec auto
```

### 常用参数说明

| 参数 | 说明 |
| :--- | :--- |
| `--preset <fast\|balanced\|ultra\|custom>` | 压缩预设档位（默认 `balanced`） |
| `--codec <auto\|store\|deflate\|zstd\|lzma2\|lzma\|bzip2\|ppmd>` | 显式指定编码器（默认 `auto` 按格式选择） |
| `--level <N>` | 压缩级别覆写 |
| `--dict-mb <N>` | 7z LZMA2/LZMA 字典大小（MB） |
| `--block-mb <N>` | 多线程分块压缩的块大小（MB） |
| `-j` / `--threads <N>` | 指定并发工作线程数（全局参数） |
| `--core-mode <all\|p-only\|e-only>` | CPU 调度模式（全核 / 仅性能核 / 仅能效核后台静音，全局参数） |
| `--smart-store <true\|false>` | 是否启用 Smart Store 智能直存（默认开启） |
| `--solid-cluster <true\|false>` | 是否按类型聚类固实排序（默认开启） |
| `-p <PASSWORD>` | 设置归档加密密码 |
| `--encrypt-headers` | 加密 `.7z` 文件名与目录结构 |
| `--comment <TEXT>` | 写入 `.zip` 归档注释 |
| `-u` / `--update` | 将输入追加进已存在的归档而非重新创建 |
| `--recovery <PCT>` | 生成 PAR2 恢复集（冗余百分比 1–100，常用 5–50） |
| `--split <SIZE>` | 按分卷大小切分（如 `100MB`、`500MB`、`2GB`、`4GB`、`FAT32`） |
| `--privacy` | 隐私/纯净模式：剥离时间戳、ACL/所有者元数据并过滤 `.DS_Store`、`Thumbs.db`、`desktop.ini` 等残留文件 |
| `--delete-sources` | 压缩成功后删除源文件/目录 |
| `-x` / `--exclude <PATTERN>` | 排除匹配的文件/目录（支持逗号分隔或重复传入，如 `-x target/,node_modules/,.git/,*.tmp`） |
| `--gitignore` | 自动加载输入目录下的 `.gitignore` 忽略规则 |
| `--template <NAME>` | 应用保存在 `hyperzip.json` 中的压缩模板 |
| `--no-zip-parallel` | 关闭 ZIP 大文件并行压缩：大型 Zstd 条目回退为单帧单线程写入（严格兼容第三方 ZIP+Zstd 读取器），≥ 16 MiB 的 Deflate 条目也不再使用 pigz 式多线程分块压缩（输出仍为单个标准 Deflate 流） |
| `--json` | 输出 NDJSON 结构化进度事件，便于外部脚本或程序解析 |

> `--preset` 在不同格式下的默认级别：`.gz` / `.tar.gz` 为 `3 / 6 / 9`（`fast` / `balanced` / `ultra`）；`.zst` / `.tar.zst` 为 `1 / 9 / 19`，且未显式指定 `--level`、输入大于 2 MiB 时自动开启自适应窗口（上限 128 MiB）的 Zstd 长距离匹配；`.7z` 等其余格式为 `3 / 9 / 19`。

---

## 3. 解压归档（`hzip x`）

```powershell
# 智能解压到 ./out（单根目录直接解压，多散落文件自动创建同名子目录）
hzip x release.tar.zst -o ./out --smart

# 启用解压前 Windows Defender 查杀 + AMSI 内存扫描（RTLO 伪装文件名默认已拦截）
hzip x downloaded.zip -o ./out --defender-scan --amsi-scan

# 损坏归档：尽最大努力提取，并仅解压指定条目
hzip x broken.zip -o ./out --fault-policy best-effort --only "src/main.rs"
```

### 解压与安全相关参数

| 参数 | 说明 |
| :--- | :--- |
| `-o <DIR>` | 输出目录（默认当前目录 `.`） |
| `--smart` | 智能解压：单根目录直接解压、多散落文件自动建同名子目录 |
| `--overwrite <true\|false>` | 是否覆盖已存在文件（默认 `true`） |
| `--conflict <overwrite\|skip\|rename>` | 同名文件冲突策略：覆盖 / 跳过 / 自动重命名（`文件 (1).ext`），默认 `overwrite` |
| `-p <PASSWORD>` | 解密密码 |
| `--no-vault` | 禁用自动尝试 DPAPI 密码本解锁 |
| `--encoding <auto\|utf-8\|gbk\|gb18030\|shift-jis\|big5\|euc-kr\|windows-1252>` | 文件名编码（默认 `auto`） |
| `--fault-policy <strict\|skip-corrupt\|best-effort>` | 损坏归档容错策略（默认 `strict`） |
| `--only <PATH...>` | 仅解压指定条目路径 |
| `--max-ratio <FLOAT>` | 覆写 Zip Bomb 单文件解压比阈值（默认 `100.0`） |
| `--no-motw` | 禁用 Mark of the Web (`:Zone.Identifier`) 标记继承（默认开启继承） |
| `--defender-scan` | 解压前调用系统 Windows Defender (`MpCmdRun.exe`) 快速查杀 |
| `--amsi-scan` | 使用 Windows 原生 AMSI 接口扫描解压出的内存缓冲区 |
| `--block-rtlo` | 显式开启 RTLO / 双向反转字符硬拦截（现已默认开启） |
| `--no-block-rtlo` | 关闭默认的 RTLO / 双向反转字符硬拦截（列表中仍会转义高亮显示） |
| `--no-defender` | 即使启用了 Defender 查杀，也跳过自定义扫描（用于打包/自解压包误报） |

---

## 4. 列表浏览与安全审计（`hzip l` / `hzip t`）

```powershell
# 列出归档条目（支持指定编码防止历史压缩包中文/日文乱码）
hzip l legacy.zip --encoding gbk

# 指定密码列出加密归档（或加 --no-vault 禁用自动尝试密码本）
hzip l secret.7z -p "MyPassword" --no-vault

# 按子串或正则过滤条目
hzip l archive.zip -f "\.(rs|md)$"

# 完整性校验与安全防护审计（检测 Zip Slip / Zip Bomb / 损坏条目）
hzip t archive.zip -p "MyPassword" --encoding auto
```

> `hzip t` 校验失败时返回退出码 `2`，便于 CI 直接判定。

---

## 4.5 包内条目增删（`hzip a -u` / `hzip d`）

对可写归档（`.zip` / `.7z` / `.tar.*`）执行包内增删改。为保持归档结构一致与崩溃安全，修改时会先把保留/新增内容写入同目录临时归档再原子替换原文件，而非原地修补：

- **ZIP**：逐条复制保留条目并追加新条目到临时归档后替换原文件。
- **7z / `.tar.*`**：先解包到临时目录，合并增删内容后重新生成归档并替换原文件。

```powershell
# 向已有归档追加新文件（也可直接用 hzip a 配合 -u）
hzip a out.zip ./extra -u

# 从可写归档中删除指定条目（修改加密 .7z 需提供密码）
hzip d out.zip "docs/old.pdf" "build/tmp.txt" -p "MyPassword"

# 重命名可写归档内条目（别名 rename / mv）
hzip rn out.zip "docs/old.pdf" "docs/new.pdf" -p "MyPassword"

# 查看、原地修改或清空 ZIP 归档注释（O(1)，无需重建归档）
hzip comment out.zip
hzip comment out.zip "release v2.0.0"
hzip comment out.zip --clear
```

### 批量操作（`batch-compress` / `batch-extract` / `batch-convert`）

```powershell
# 每个输入各自打包为独立归档（别名 bc）
hzip batch-compress ./dir1 ./dir2 --to 7z -o ./out --preset balanced --gitignore

# 并发把多个归档解压到各自同名子目录（别名 bx；--jobs 默认自动 1..4）
hzip batch-extract *.zip -o ./extracted --conflict rename --jobs 4

# 批量转封装为另一可写格式（别名 bconv；--keep-password 与 --out-password 互斥）
hzip batch-convert *.rar --to tar.zst -o ./converted --encoding auto --jobs 2
```

### 压缩配置模板（`hzip template`）

```powershell
# 查看、保存、删除 hyperzip.json 中共享的压缩模板
hzip template list
hzip template save release --format 7z --preset ultra --encrypt-headers --gitignore -x target/,node_modules/
hzip template remove release
```

---

## 4.6 损坏归档抢救（`hzip repair`）

当归档整体损坏、同目录没有可用的 `.par2` 恢复集时，直接以尽最大努力策略逐条目抢救：

```powershell
# 优先使用同目录 .par2 恢复集重建；若无则回退到 ZIP 原始局部文件头扫描器
hzip repair broken.zip -o ./recovered --encoding auto
```

---

## 4.7 归档对比（`hzip diff`）

按条目比较两个归档（base → target）。只比较归档内相对路径、大小与 CRC32，不比较原始字节，因此支持跨格式对比（例如 `.zip` 与 `.7z`）。

```powershell
# 比较两个归档并列出新增 / 删除 / 修改条目
hzip diff old.zip new.zip

# 分别提供两个归档的密码，并显示未变化条目
hzip diff base.7z target.7z -p "BasePass" --target-password "TargetPass" --include-identical
```

| 参数 | 说明 |
| :--- | :--- |
| `<BASE>` / `<TARGET>` | 基础（旧）与目标（新）归档路径 |
| `-p` / `--base-password` | 基础归档密码 |
| `--target-password` | 目标归档密码 |
| `--no-vault` | 禁用 DPAPI 密码本自动尝试 |
| `--encoding <...>` | 文件名编码（默认 `auto`） |
| `--include-identical` | 在报告中包含未变化（`identical`）条目 |
| `--json` | 输出结构化 JSON 报告 |

报告将每个条目归为 `added` / `removed` / `modified`（CRC32 或内容变化）/ `size-changed`（大小变化但 CRC 相同）/ `identical`。

---

## 4.8 增量补丁（`hzip patch`）

先对比两个归档，再把 target 中新增、修改或大小变化的条目打包为独立补丁归档，适合备份场景的“只留增量”。

```powershell
# 生成仅包含增量条目的 patch.zip
hzip patch old.zip new.zip patch.zip --preset fast

# 加密归档：-p 为基础归档密码，--target-password 为目标归档密码，--password 为补丁本身密码
hzip patch base.7z target.7z patch.7z -p "BasePass" --target-password "TargetPass" --password "PatchPass"
```

| 参数 | 说明 |
| :--- | :--- |
| `<BASE>` / `<TARGET>` / `<OUTPUT>` | 基础归档、目标归档与补丁归档路径（输出须为可写格式） |
| `-p` / `--base-password` | 基础归档密码 |
| `--target-password` | 目标归档密码 |
| `--password` | 补丁归档自身的加密密码 |
| `--preset` / `--codec` / `--level` | 补丁归档的压缩参数 |
| `--encrypt-headers` | 加密补丁 `.7z` 的文件名/头 |
| `--no-vault` | 禁用 DPAPI 密码本自动尝试 |

---

## 4.9 只读归档转封装（`hzip convert`）

将 `.rar` / `.cab` / `.iso` / `.msi` 等只读归档解包到临时目录，再重新打包为可写归档（`.zip` / `.7z` / `.tar.*`）。

```powershell
# MSI 安装包转为 ZIP
hzip convert setup.msi setup.zip

# RAR 转为加密 7z，并按 500MB 分卷 + 10% PAR2 恢复集
hzip convert old.rar new.7z -p "RarPass" --out-password "NewPass" --split 500MB --recovery 10
```

| 参数 | 说明 |
| :--- | :--- |
| `<INPUT>` / `<OUTPUT>` | 输入归档与输出归档（输出必须是可写格式） |
| `-p` / `--password` | 输入归档密码 |
| `--out-password` | 输出归档密码 |
| `--preset` / `--codec` / `--level` | 输出归档压缩参数 |
| `--encrypt-headers` | 加密输出 `.7z` 文件名/头 |
| `--split` / `--recovery` | 输出分卷大小与 PAR2 冗余百分比 |
| `--delete-source` | 转换成功后删除输入归档 |
| `--no-vault` | 禁用输入归档的 DPAPI 密码本自动尝试 |

---

## 5. 并发哈希计算与校验（`hzip hash`）

```powershell
# 并发计算哈希并导出 .sha256 清单
hzip hash file1.bin --export checksums.sha256 --algo sha256

# 验证标准 .sha256 / .blake3 / .crc32 校验清单
# 未显式传入 --algo 时，按清单扩展名自动推断算法（.blake3/.b3 → BLAKE3，.crc32/.sfv → CRC32，其余 → SHA-256）
hzip hash --verify checksums.sha256
hzip hash --verify checksums.blake3
```

> `--algo` 仅用于导出清单或显式覆盖验证算法；验证时省略它会自动按清单扩展名推断，导出时省略则默认使用 `SHA-256`。不带 `--export` / `--verify` 时，`hzip hash <文件...>` 会同时输出 `BLAKE3` / `SHA-256` / `CRC32`。清单验证存在失败条目时返回退出码 `2`。

---

## 5.5 国密 SM2 + SM3 签名与验签（`hzip sm2`）

基于 GM/T 0003-2012 的 SM2 签名与验签，生成 `.sm2` 签名信封：

```powershell
# 生成 SM2 密钥对（可选 --dist-id，默认 1234567812345678）
hzip sm2 keygen

# 使用私钥文件签发签名（推荐 --key-file、--secret-key-stdin 或环境变量 HYPERZIP_SM2_SECRET_KEY）
hzip sm2 sign release.zip --key-file ./sm2.key -o release.zip.sm2

# 验证签名（可选 --public-key 强制校验签名者公钥）
hzip sm2 verify release.zip --sig release.zip.sm2 --public-key <SEC1_HEX>
```

---

## 6. PAR2 恢复集（`hzip par2`）

标准 PAR2 2.0 恢复集（切片级 Reed-Solomon），适合长期归档与网盘传输后的损坏修复：

```powershell
# 为归档生成 10% 冗余度的 PAR2 恢复集（默认输出 <首个文件>.par2）
hzip par2 create backup.zip -r 10

# 自定义切片大小 / 切片数 / 恢复块数量与输出路径
hzip par2 create backup.zip --block-size 1MB --blocks 512 --recovery-blocks 64 -o backup.par2

# 校验数据文件（完整或“损坏但可修复”返回 0；损坏且无法修复返回 2）
hzip par2 verify backup.zip.par2

# 修复缺失或损坏的数据文件（默认原地修复，可用 -o 输出到新目录；修复后仍有文件未通过校验返回 2）
hzip par2 repair backup.zip.par2

# 强制使用 CPU 生成恢复块（关闭 D3D12 GPU 加速）
hzip par2 create backup.zip -r 10 --no-gpu
```

> `par2 create -r` 取值范围 `1–100`；`--recovery-blocks` 优先于 `-r`，`--blocks` 用于固定每个文件的源切片数。
> 恢复块生成与修复在总输入 ≥ 256 MiB、恢复块 ≥ 32 且工作量达到阈值时自动启用 D3D12 GPU 加速（进度事件带 `(GPU)` 标记）；无可用 GPU 或任一 GPU 步骤失败时自动回退 CPU。`--no-gpu` 可强制仅用 CPU。

---

## 7. 本地 DPAPI 密码本管理（`hzip vault`）

若共享配置启用了 `require_windows_hello_for_vault`，所有 `hzip vault` 子命令、`hzip pw gen --save-label` 以及命令行的自动尝试密码本（`x` / `l` / `t` / `d` / `a -u` / `repair` / `diff` / `patch` / `convert`）都会先调用 Windows Hello 验证；未验证时不会自动使用密码本。

```powershell
# 向系统 DPAPI 加密密码本添加常用密码
hzip vault add --label "常用密码" --password "secret123"

# 查看已保存的密码标签列表（永不输出明文）
hzip vault list

# 按列表显示的条目 ID 删除密码
hzip vault remove 3
```

---

## 7.5 分卷切分与合并（`hzip split` / `hzip join`）

将任意文件切成 `.001`/`.002`… 编号分卷（`--size` 默认 `100MB`），或反向合并。压缩时也可以直接用 `hzip a --split` 生成多卷归档，打开时无需手动合并。

```powershell
# 将大文件切成 500MB 分卷（切完删除原文件）
hzip split big.bin --size 500MB --remove-source

# 从第一卷 .001 反向合并为单文件
hzip join big.bin.001 -o big_joined.bin
```

---

## 8. 强密码生成与弱口令检测（`hzip pw`）

```powershell
# 生成 24 位高熵随机密码（默认 20 位，可加 --no-symbols 排除符号）并可选存入 DPAPI 密码本
hzip pw gen --length 24 --save-label "发布包备份"

# 评估密码强度与常见弱口令/泄露风险
hzip pw check "MyStr0ng!Pass#2026"
```

---

## 9. 基准测试与格式对比报告（`hzip bench`）

`hzip bench` 会运行两部分测试：
1. **格式 / 压缩级别对比矩阵**：对同一测试语料逐个组合执行压缩与解压（可跳过解压），统计归档大小、压缩率（归档大小/原始大小）、节省比例、压缩耗时与吞吐（MB/s）、解压耗时与吞吐（MB/s），并给出最小体积、最快压缩与最快解压结论。
2. **引擎基线压测**：保留原有的 ZIP Fast 压缩、多线程 vs 单线程解压加速比、流式 `tar.zst` 以及 32 MB 哈希吞吐指标。

默认语料为 4,000 个合成 4 KiB 文件（文本 token + 25% 随机字节混合，避免极端 Zip Bomb 比例）；默认对比 `zip,7z,tar.zst,tar.gz` × `fast,balanced,ultra`。

```powershell
# 默认运行格式 × 预设档位（fast / balanced / ultra）对比
hzip bench

# 自定义对比格式与预设档位
hzip bench --formats zip,7z,tar.zst,tar.xz,tar.gz --presets fast,balanced,ultra

# 指定数值压缩级别（与 --presets 互斥；各级编码器超界时自动夹取有效范围）
# 如 ZIP deflate 夹取 0..9、7z 0..9、tar.zst 1..22、tar.br 0..11
hzip bench --formats zip,7z,tar.zst --levels 1,5,9,15

# 使用自己的目录或单文件作为压测语料，跑 3 轮取平均值并跳过解压测速
hzip bench --input ./src --formats zip,7z,tar.zst --presets fast,balanced --rounds 3 --skip-extract

# 同时导出 Markdown、CSV、自包含 HTML 与 JSON 报告（--report 可重复）
hzip bench --small-files 2000 --report bench.md --report bench.csv --report bench.html --report bench.json

# 结构化 JSON 输出（保留原有基线字段，并新增 comparison 与 reports 字段）
hzip --json bench --formats zip,7z --presets fast,balanced
```

| 参数 | 说明 |
| :--- | :--- |
| `--small-files <N>` | 合成语料的小文件数量（每个约 4 KiB，默认 `4000`） |
| `--formats <LIST>` | 逗号分隔的待对比格式（默认 `zip,7z,tar.zst,tar.gz`）。支持 `zip`、`7z`、`tar`、`tar.gz`、`tar.zst`、`tar.xz`、`tar.bz2`、`tar.br`、`tar.lz4` 及别名（如 `tgz`、`tzst`）；`.gz`/`.zst` 等单文件流格式仅在配合 `--input <单文件>` 时可测 |
| `--presets <LIST>` | 逗号分隔预设档位：`fast,balanced,ultra`（默认三者全跑）；与 `--levels` 互斥 |
| `--levels <LIST>` | 逗号分隔显式压缩级别（例如 `1,5,9`），按编码器范围夹取；与 `--presets` 互斥 |
| `--input <PATH>` | 使用指定文件或目录替代内置合成语料 |
| `--rounds <N>` | 每个组合的重复轮数，报告取平均值（默认 `1`） |
| `--skip-extract` | 只测压缩率与压缩速度，跳过解压测速 |
| `--report <PATH>` / `--output <PATH>` | 导出报告文件，按扩展名识别 `.md`（Markdown 表格）、`.csv`、`.html`（内联样式与对比图卡片的独立网页）、`.json`；可重复传入同时导出多种格式 |

> `--json` 模式输出单个 JSON 对象：原有 `zip_compress_ms`、`parallel_speedup_x`、`tar_zst_stream_ms`、`blake3_32mb_mb_per_sec` 等字段保持不变；`comparison.rows` 中每项包含 `format`、`codec`、`preset`、`level`、`archive_bytes`、`ratio_percent`、`savings_percent`、`compress_ms`、`compress_mb_s`、`extract_ms`（跳过时为 `null`）、`extract_mb_s` 等字段。单流格式（如 `.zst`）只压缩单文件，因此多文件语料请使用 `.tar.zst`。

---

## 10. 右键菜单与文件关联注册（`hzip shell`）

免管理员权限写入 `HKCU`，注册 Windows 10/11 资源管理器一级右键菜单（便携模式下拒绝写入注册表）。GUI 也提供等价入口（设置 → 注册/卸载右键菜单）。

```powershell
# 注册右键菜单，并同时关联压缩包文件扩展名
hzip shell register --associate

# 彻底卸载全部 HKCU 注册表项
hzip shell unregister
```

---

## 11. JSON / NDJSON 输出（`--json`）

所有子命令都接受全局 `--json`。进度事件逐行输出到 stdout，每行一个 JSON 对象：

```json
{"event":"progress","stage":"compress","current_item":"src/main.rs","processed_entries":12,"total_entries":120,"processed_bytes":1048576,"total_bytes":10485760,"speed_bytes_per_sec":52428800.0,"percent":10.0}
```

完成与查询类输出：

| 子命令 | `--json` 输出 |
| :--- | :--- |
| `a` / `x` / `patch` / `convert` / `par2 create` / `par2 repair` | `{"event":"complete","result":{...}}` |
| `a -u` / `d` | `{"event":"complete","action":"update"}` 或 `{"event":"complete","action":"delete"}` |
| `l` | `{"info":{...},"entries":[...]}` |
| `t` / `hash --verify` / `repair` / `diff` / `pw check` | 对应报告对象的 JSON |
| `split` / `join` | `{"volumes":[...]}` / `{"output":"...","bytes":N}` |
| `info` | 本机诊断信息 + 全部格式能力 JSON |
| `bench` | 引擎基线指标 + `comparison` 格式/级别对比矩阵 + `reports` 已导出报告路径 |
| `vault list` / `pw gen` | 标签列表 / `{"password":"...","strength":{...}}`（`pw gen` 会输出明文密码） |

> 未启用 `--json` 时，进度行写入 stderr，人类可读结果写入 stdout。