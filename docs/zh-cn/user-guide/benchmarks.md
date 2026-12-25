# 性能对比实测

> 全部数据均为本地实际运行采集（每种组合先预热 1 轮，随后取 **3 轮交错平均值**，压缩与解压均按同一口径统计），不包含任何估算或引用数字。

---

## 1. 测试环境与样本

| 项目 | 详情 |
| :--- | :--- |
| **操作系统** | Microsoft Windows 11 专业工作站版 `10.0.22631` (x64) |
| **CPU** | 12th Gen Intel(R) Core(TM) i7-12700H (14 核 20 线程异构大小核) |
| **内存** | 31.7 GB RAM |
| **测试语料** | 本仓库 `crates/` + `docs/` × 8 份（冻结样本）：**1,896 个文件，23.27 MB**（`24,401,288` 字节，真实源码与 Markdown/配置文档，含重复副本以检验固实去重能力） |
| **对比工具** | `HyperZip (hzip.exe) 2.0.2`（`target\release\hzip.exe`，`fat-LTO` + 静态 CRT）<br/>`7-Zip 26.00 (x64)`（`C:\Program Files\7-Zip\7z.exe`，`.zip` 体积与 `.7z` 基准）<br/>`Bandizip 8.03 (x64)`（`C:\Program Files\Bandizip\bz.exe`，`.zip` 速度基准）<br/>`zstd 1.5.7` 官方 win64（`zstd.exe` + Windows `tar` 管道，`.tar.zst` 基准）<br/>`pigz 2.8`（`pigz.exe` + `zlib.dll` + Windows `tar` 管道，`.tar.gz` 基准）<br/>`WinRAR 7.30 (x64)`（`C:\Program Files\WinRAR\Rar.exe`，跨格式综合参考） |
| **二进制体积** | `hzip.exe`：**8.71 MB**（`9,136,128` 字节，静态 CRT）<br/>`7z.exe` + `7z.dll`：**0.55 MB + 1.82 MB = 2.37 MB**<br/>Bandizip `bz.exe` + `ark.x64.dll`：**0.60 MB + 2.90 MB = 3.50 MB**<br/>`zstd.exe`：**1.53 MB**<br/>`pigz.exe` + `zlib.dll`：**0.41 MB + 0.09 MB = 0.50 MB**<br/>`Rar.exe`：**0.78 MB** |

> 注：原版 **7-Zip 26.00** 对 `.zst` 仅支持读取（`K` 标记），不支持创建 `.tar.zst`；`.tar.zst` 改用官方 `zstd 1.5.7` + `tar` 管道对标，`.tar.gz` 改用 `pigz 2.8` + `tar` 管道对标。

---

## 2. `.zip` 对比（HyperZip vs 7-Zip vs Bandizip）

| 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 7,014.8 KB | 29.44% | **66.3 ms** | **351.2 MB/s** | **216.4 ms** | **107.5 MB/s** |
| **7-Zip 26.00** | `mx=1` | **6,768.7 KB** | **28.41%** | 146.4 ms | 158.9 MB/s | 813.9 ms | 28.6 MB/s |
| **Bandizip 8.03** | `lv=1` | 9,090.8 KB | 38.15% | 154.4 ms | 150.7 MB/s | 525.3 ms | 44.3 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 6,540.2 KB | 27.45% | **93.2 ms** | **249.6 MB/s** | **226.1 ms** | **102.9 MB/s** |
| **7-Zip 26.00** | `mx=5` | **6,475.3 KB** | **27.17%** | 336.4 ms | 69.2 MB/s | 839.8 ms | 27.7 MB/s |
| **Bandizip 8.03** | `lv=5` | 6,639.0 KB | 27.86% | 170.9 ms | 136.1 MB/s | 538.9 ms | 43.2 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 6,485.0 KB | 27.21% | **106.2 ms** | **219.0 MB/s** | **218.9 ms** | **106.3 MB/s** |
| **7-Zip 26.00** | `mx=9` | **6,396.0 KB** | **26.84%** | 1,715.4 ms | 13.6 MB/s | 852.0 ms | 27.3 MB/s |
| **Bandizip 8.03** | `lv=9` | 6,579.9 KB | 27.61% | 207.8 ms | 112.0 MB/s | 499.7 ms | 46.6 MB/s |

**观察**：
- **解压速度**：`hzip` 为全场最快（216–226 ms），比 `Bandizip 8.03`（500–539 ms）快约 **2.3×–2.4×**，比 `7-Zip 26.00`（814–852 ms）快约 **3.7×–3.9×**。
- **压缩速度**：`hzip` 三档为 66.3 / 93.2 / 106.2 ms（219–351 MB/s），同档均快于 `Bandizip`（154.4 / 170.9 / 207.8 ms，约 **1.8×–2.3×**）；对 `7-Zip` 同档分别快约 **2.2× / 3.6× / 16.2×**。
- **压缩率**：`7-Zip` 三档体积仍最小；`hzip` 三档均优于 `Bandizip`（`fast` 小约 **22.8%**，`balanced` 小约 **1.5%**，`ultra` 小约 **1.4%**）；与 `7-Zip` 同档相比体积分别大约 **3.6% / 1.0% / 1.4%**。
- **测量波动**：主机负载/温度会让不同时段整体耗时出现约 ±10% 的波动，横向比较以同一轮交错测量为准。

---

## 3. `.7z` 对比（HyperZip vs 7-Zip）

| 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | **1,073.7 KB** | **4.51%** | 329.2 ms | 70.7 MB/s | **303.8 ms** | **76.6 MB/s** |
| **7-Zip 26.00** | `mx=1` | 4,710.8 KB | 19.77% | **290.2 ms** | **80.2 MB/s** | 704.1 ms | 33.0 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 574.7 KB | 2.41% | **1,648.8 ms** | **14.1 MB/s** | **283.9 ms** | **82.0 MB/s** |
| **7-Zip 26.00** | `mx=5` | **515.2 KB** | **2.16%** | 3,910.8 ms | 6.0 MB/s | 687.6 ms | 33.8 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 539.2 KB | 2.26% | **2,772.1 ms** | **8.4 MB/s** | **292.5 ms** | **79.6 MB/s** |
| **7-Zip 26.00** | `mx=9` | **504.0 KB** | **2.12%** | 4,911.8 ms | 4.7 MB/s | 706.4 ms | 32.9 MB/s |

**观察**：
- **压缩率**：`7-Zip` 在 `balanced` / `ultra` 档体积仍最小，`hzip` 分别大约 59.5 KB（约 11.5%）与 35.2 KB（约 7.0%）；`fast` 档 `hzip` 开启固实去重后为 4.51%，显著小于 `7-Zip mx=1` 的 19.77%。
- **解压**：`hzip` 为 284–304 ms，比 `7-Zip`（688–706 ms）快约 **2.3×–2.4×**。
- **压缩**：`balanced` 比 `7-Zip mx=5` 快约 **2.4×**（1,649 vs 3,911 ms），`ultra` 比 `mx=9` 快约 **1.8×**（2,772 vs 4,912 ms）；`fast` 档略慢于 `mx=1`（329 vs 290 ms，约 13%）。

---

## 4. `.tar.zst` 对比（HyperZip vs 官方 zstd 1.5.7 + tar）

| 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 807.0 KB | 3.39% | 159.7 ms | 145.7 MB/s | **272.3 ms** | **85.5 MB/s** |
| **zstd 1.5.7 + tar** | `-3` | **728.8 KB** | **3.06%** | **138.9 ms** | **167.5 MB/s** | 541.1 ms | 43.0 MB/s |
| **HyperZip (`hzip`)** | `balanced` | **622.0 KB** | **2.61%** | 174.0 ms | 133.8 MB/s | **256.6 ms** | **90.7 MB/s** |
| **HyperZip (`hzip`)** | `ultra` | **534.8 KB** | **2.24%** | 1,679.0 ms | 13.9 MB/s | **242.6 ms** | **95.9 MB/s** |
| **zstd 1.5.7 + tar** | `-19` | 535.8 KB | 2.25% | **1,548.8 ms** | **15.0 MB/s** | 533.0 ms | 43.7 MB/s |

**观察**：
- **`fast` 档**：开启自适应窗口 LDM 后，`hzip fast` 用 159.7 ms 压到 807.0 KB（3.39%），与官方 `zstd -3 --long=27`（138.9 ms / 728.8 KB）接近，解压快约 **2.0×**（272.3 vs 541.1 ms）。
- **`balanced` 档**：`hzip` 用 174.0 ms 压到 **622.0 KB（2.61%）**，相比 `zstd -3` 体积小约 **14.7%**，解压快约 **2.1×**。
- **`ultra` 档**：`hzip` 534.8 KB 与 `zstd -19`（535.8 KB）基本持平且略小，压缩耗时差约 8%，解压快约 **2.2×**（242.6 vs 533.0 ms）。
- **解压速度**：`hzip` 三档为 243–272 ms，整体比 `zstd + tar`（533–541 ms）快约 **2.0×–2.2×**。

---

## 5. `.tar.gz` 对比（HyperZip vs pigz 2.8 + tar）

| 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 5,870.4 KB | 24.64% | **202.6 ms** | **114.8 MB/s** | 288.0 ms | 80.8 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 5,471.9 KB | 22.96% | 224.5 ms | 103.7 MB/s | 281.7 ms | 82.6 MB/s |
| **pigz 2.8 + tar** | `-6` | 5,468.0 KB | 22.95% | 203.6 ms | 114.3 MB/s | 580.7 ms | 40.1 MB/s |
| **HyperZip (`hzip`)** | `ultra` | **5,394.6 KB** | **22.64%** | 251.1 ms | 92.7 MB/s | **280.0 ms** | **83.1 MB/s** |

**观察**：
- **压缩速度与体积**：`hzip fast`（202.6 ms）与 `pigz -6`（203.6 ms）持平；`hzip balanced`（224.5 ms / 5,471.9 KB）与 `pigz -6`（5,468.0 KB）体积基本一致、耗时略慢约 10%；`hzip ultra`（5,394.6 KB，251.1 ms）体积最小，比 `pigz -6` 小约 **1.3%**。
- **解压速度**：`hzip` 三档为 280–288 ms，比 `pigz + tar`（580.7 ms）快约 **2.0×–2.1×**。

---

## 6. 跨格式综合（WinRAR 7.30 RAR5 固实 vs HyperZip `.7z` / `.tar.zst`）

| 格式 | 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`.rar`** | **WinRAR 7.30（RAR5 固实）** | `m1` | 1,275.4 KB | 5.35% | 444.0 ms | 52.4 MB/s | 960.3 ms | 24.2 MB/s |
| **`.rar`** | **WinRAR 7.30（RAR5 固实）** | `m3` | 1,055.6 KB | 4.43% | 725.7 ms | 32.1 MB/s | 893.7 ms | 26.0 MB/s |
| **`.rar`** | **WinRAR 7.30（RAR5 固实）** | `m5` | 1,030.4 KB | 4.32% | 967.8 ms | 24.0 MB/s | 913.2 ms | 25.5 MB/s |
| **`.7z`** | **HyperZip (`hzip`)** | `fast` | 1,073.7 KB | 4.51% | 329.2 ms | 70.7 MB/s | 303.8 ms | 76.6 MB/s |
| **`.7z`** | **HyperZip (`hzip`)** | `balanced` | 574.7 KB | 2.41% | 1,648.8 ms | 14.1 MB/s | 283.9 ms | 82.0 MB/s |
| **`.7z`** | **HyperZip (`hzip`)** | `ultra` | 539.2 KB | 2.26% | 2,772.1 ms | 8.4 MB/s | 292.5 ms | 79.6 MB/s |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `fast` | 807.0 KB | 3.39% | **159.7 ms** | **145.7 MB/s** | 272.3 ms | 85.5 MB/s |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `balanced` | 622.0 KB | 2.61% | 174.0 ms | 133.8 MB/s | 256.6 ms | 90.7 MB/s |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `ultra` | **534.8 KB** | **2.24%** | 1,679.0 ms | 13.9 MB/s | **242.6 ms** | **95.9 MB/s** |

**观察**：
- **压缩率**：`hzip .7z` 的 `balanced` / `ultra`（574.7 / 539.2 KB）比 `WinRAR m5`（1,030.4 KB）小约 **44% / 48%**；`hzip .tar.zst ultra`（534.8 KB）为全场最小，连 `hzip .tar.zst fast`（807.0 KB）都小于 `WinRAR m5`。
- **压缩速度**：`hzip .tar.zst balanced` 仅用 174.0 ms，比 `WinRAR m5`（967.8 ms）快约 **5.6×**，体积小约 **39.6%**；`hzip .7z fast`（329.2 ms）比 `WinRAR m1`（444.0 ms）更快、体积也更小（1,073.7 vs 1,275.4 KB）；`hzip .7z balanced` / `ultra` 压缩慢于 `WinRAR m5`。
- **解压速度**：`WinRAR` 为 894–960 ms，`hzip .7z` 为 284–304 ms（快约 **3.0×–3.2×**），`hzip .tar.zst` 为 243–272 ms（快约 **3.3×–3.8×**）。
- **结论**：在这份含重复副本的源码语料上，`hzip` 的 `.tar.zst`（`fast` / `balanced`）在压缩速度、解压速度与体积三个维度上全面领先 RAR5 固实；`.7z` 则在极限压缩率与解压速度上显著领先。

---

## 7. 测试局限性说明

以下数据仅作为相同测试条件下的横向参考，不能等同于所有场景下的综合强弱结论：

- **重复语料放大固实去重**：样本由 `crates/` + `docs/` 复制 8 份组成，会显著放大默认开启固实或大窗口 LDM 去重的优势（例如 `.7z fast` 相比默认非固实的 `7-Zip mx=1`、`.tar.zst balanced` 相比 `zstd -3`）；在无重复语料上差距会明显收窄。
- **管道开销**：`.tar.zst` 与 `.tar.gz` 的对标工具使用 `tar | zstd/pigz` 管道流程，在 Windows 下包含 `cmd.exe`、匿名管道与单线程 `bsdtar` 写盘开销，因此解压倍数反映的是 CLI 管道流程而非纯编码器解码速度。
- **档位不完全对等**：`zstd` 仅测了 `-3` 与 `-19`（未测 `-1`/`-9`），`pigz` 仅测了 `-6`（未测 `-3`/`-9`），不同工具的默认线程数与元数据策略也不尽相同。
- **热缓存小样本**：23.27 MB 样本经 1 轮预热后全部命中系统页缓存，未覆盖冷磁盘 I/O、无重复真实项目、单一大文件（≥100 MiB）、加密归档及峰值内存占用。

---

## 8. 总结与复现命令

- **综合表现**：在 23.27 MB 源码语料下，HyperZip 2.0.2 在 **`.zip`** 上三档压缩均快于 Bandizip 同档（约 1.8×–2.3×），对 7-Zip `mx=9` 快约 **16.2×**，解压领先全部对手（比 Bandizip 快 2.3×–2.4×、比 7-Zip 快 3.7×–3.9×）。在 **`.7z`** 上 `balanced`/`ultra` 压缩快 1.8×–2.4×、解压快 2.3×–2.4×。在 **`.tar.zst`** 上 `balanced` 比官方 `zstd -3` 体积小约 14.7%，`ultra` 与 `zstd -19` 体积持平略小，三档解压快约 2.0×–2.2×。在 **`.tar.gz`** 上 `balanced` 体积与 `pigz -6` 基本一致、耗时略慢约 10%，解压快约 2.0×–2.1×。
- **复现对标命令**（语料目录记为 `corpus`）：

```powershell
# HyperZip
hzip a out.zip corpus --preset balanced
hzip a out.7z corpus --preset balanced
hzip a out.tar.zst corpus --preset balanced
hzip a out.tar.gz corpus --preset balanced

# Bandizip（.zip 速度基准）
bz c -l:1 -r -y out.zip corpus
bz c -l:5 -r -y out.zip corpus
bz c -l:9 -r -y out.zip corpus

# 7-Zip（.zip 体积与 .7z 基准）
7z a -mx=1 out.zip corpus
7z a -mx=5 out.zip corpus
7z a -mx=9 out.zip corpus
7z a -mx=1 out.7z corpus
7z a -mx=5 out.7z corpus
7z a -mx=9 out.7z corpus

# 官方 zstd（.tar.zst 基准）
tar -cf - corpus | zstd -T0 --long=27 -3 -o out.tar.zst -f
tar -cf - corpus | zstd -T0 --long=27 -19 -o out.tar.zst -f

# pigz（.tar.gz 基准）
tar -cf - corpus | pigz -6 > out.tar.gz

# WinRAR（跨格式综合）
rar a -r -s -m1 out.rar corpus
rar a -r -s -m3 out.rar corpus
rar a -r -s -m5 out.rar corpus
```
