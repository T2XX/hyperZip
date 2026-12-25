# 性能对比实测

本文档记录 **HyperZip (`hzip.exe` 2.0.0)** 与市面/系统常见压缩工具在同一台机器、同一份样本上的实测对比数据，供选型与后续性能优化参考。

> 全部数据均为本地实际运行采集（除 PowerShell 耗时过长测 1 轮外，其余均取 **2 轮平均值**），不包含任何估算或引用数字。

---

## 1. 测试环境与样本

| 项目 | 详情 |
| :--- | :--- |
| **操作系统** | Microsoft Windows 11 专业工作站版 `10.0.22631` (x64) |
| **CPU** | 12th Gen Intel(R) Core(TM) i7-12700H (14 核 20 线程异构大小核) |
| **内存** | 31.7 GB RAM |
| **测试语料** | 本仓库 `crates/` + `docs/` × 8 份：**1,872 个文件，21.93 MB**（`22,990,632` 字节，真实源码与 Markdown/配置文档，含重复副本以检验固实去重能力） |
| **对比工具** | `HyperZip (hzip.exe) 2.0.0`（`target\release\hzip.exe`）<br/>`7-Zip 26.00 (x64)`（`C:\Program Files\7-Zip\7z.exe`）<br/>`Windows bsdtar 3.7.7`（`libarchive 3.7.7` + `libzstd 1.5.4` + `zlib 1.2.5.f-ipp`）<br/>`PowerShell Compress-Archive / Expand-Archive`（`Optimal`） |
| **二进制体积** | `hzip.exe`：**8.74 MB**（静态 CRT）<br/>`7z.exe` + `7z.dll`：**0.55 MB + 1.82 MB = 2.37 MB** |

> 注：原版 **7-Zip 26.00** 对 `.zst` 仅支持读取（`K` 标记），不支持创建 `.tar.zst`；`.tar.zst` 与 `.tar.gz` 改为对比 Windows 内置 `bsdtar 3.7.7`。

---

## 2. `.zip` 对比（HyperZip vs 7-Zip vs PowerShell）

| 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 8,510.6 KB | 37.91% | 379 ms | 57.9 MB/s | **317 ms** | **69.2 MB/s** |
| **7-Zip 26.00** | `mx=1` | **6,376.5 KB** | **28.40%** | **188 ms** | **116.8 MB/s** | 941 ms | 23.3 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 6,192.3 KB | 27.58% | **426 ms** | **51.5 MB/s** | **367 ms** | **59.8 MB/s** |
| **7-Zip 26.00** | `mx=5` | **6,104.4 KB** | **27.19%** | 463 ms | 47.3 MB/s | 1,002 ms | 21.9 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 6,154.0 KB | 27.41% | **567 ms** | **38.7 MB/s** | **347 ms** | **63.1 MB/s** |
| **7-Zip 26.00** | `mx=9` | **6,030.7 KB** | **26.86%** | 2,102 ms | 10.4 MB/s | 930 ms | 23.6 MB/s |
| **PowerShell** | `Optimal` | 6,108.6 KB | 27.21% | 19,950 ms | 1.1 MB/s | 19,183 ms | 1.1 MB/s |

**观察**：
- **解压速度**：`hzip` 自研 `memmap2` + Rayon 中央目录并发解压器比 `7-Zip 26.00` 快 **2.7×～3.0×**，比 PowerShell `Expand-Archive` 快 **50×+**。
- **压缩速度**：`balanced` 略快于 `7-Zip mx=5`（426 ms vs 463 ms）；`ultra` 比 `7-Zip mx=9` 快 **3.7×**（567 ms vs 2,102 ms），体积相差约 2%。
- **待优化项**：`fast` 档（Deflate level 1）压缩率 `37.91%` 偏大、速度也慢于 `7-Zip mx=1`（`28.40%` / `188 ms`）。

---

## 3. `.7z` 对比（HyperZip vs 7-Zip）

| 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 4,649.0 KB | 20.71% | 291 ms | 75.5 MB/s | **842 ms** | **26.0 MB/s** |
| **7-Zip 26.00** | `mx=1` | **4,416.1 KB** | **19.67%** | **283 ms** | **77.4 MB/s** | 922 ms | 23.8 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 490.6 KB | 2.19% | 4,621 ms | 4.7 MB/s | **629 ms** | **34.8 MB/s** |
| **7-Zip 26.00** | `mx=5` | **484.3 KB** | **2.16%** | **4,173 ms** | **5.3 MB/s** | 689 ms | 31.8 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 480.1 KB | 2.14% | **5,236 ms** | **4.2 MB/s** | **566 ms** | **38.7 MB/s** |
| **7-Zip 26.00** | `mx=9` | **473.8 KB** | **2.11%** | 6,586 ms | 3.3 MB/s | 853 ms | 25.7 MB/s |

**观察**：
- 开启固实块压缩与类型聚类排序后，`hzip` 的 `.7z` 压缩率与 `7-Zip 26.00` 基本持平（`balanced` 差 6.3 KB，`ultra` 差 6.3 KB）。
- **解压全面领先** `7-Zip 26.00`（`fast` 快 9%，`balanced` 快 9%，`ultra` 快 **51%**）。
- **`ultra` 压缩**比 `7-Zip mx=9` 快 **26%**（5,236 ms vs 6,586 ms）；`fast` 与 `balanced` 处于同一量级。

---

## 4. `.tar.zst` 与 `.tar.gz` 对比（HyperZip vs Windows bsdtar）

| 格式 | 工具 | 档位 | 归档大小 | 压缩率 | 压缩耗时 | 压缩速度 | 解压耗时 | 解压速度 |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `fast` | **5,035.1 KB** | **22.43%** | **207 ms** | **106.0 MB/s** | **633 ms** | **34.6 MB/s** |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `balanced` | **914.3 KB** | **4.07%** | **225 ms** | **97.4 MB/s** | **529 ms** | **41.5 MB/s** |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `ultra` | **503.0 KB** | **2.24%** | 2,048 ms | 10.7 MB/s | **645 ms** | **34.0 MB/s** |
| **`.tar.zst`** | **Windows bsdtar** | `default` | 5,084.5 KB | 22.65% | 282 ms | 77.9 MB/s | 719 ms | 30.5 MB/s |
| **`.tar.gz`** | **HyperZip (`hzip`)** | `balanced` | **5,049.0 KB** | **22.49%** | **823 ms** | **26.6 MB/s** | 693 ms | 31.6 MB/s |
| **`.tar.gz`** | **Windows bsdtar** | `default` | 5,108.9 KB | 22.76% | 902 ms | 24.3 MB/s | **666 ms** | **32.9 MB/s** |

**观察**：
- `.tar.zst` 是 **HyperZip 最突出的综合优势档**：`balanced` 档仅用 **225 ms（97.4 MB/s）** 就压到 **914.3 KB（4.07%）**——比 `bsdtar default` 更快且体积小 **5.5×**，比 `7-Zip 7z mx=5` 压缩快 **18×+**，而归档体积仍保持在 1 MB 以内。
- `.tar.gz` 下压缩略快、体积略小于 Windows `bsdtar`，解压基本持平。

---

## 5. 总结与复现命令

- **综合表现**：在 21.93 MB 源码语料下，HyperZip 在 **`.zip` 解压**、**`.zip ultra` 压缩**、**`.7z` 解压/`ultra` 压缩** 以及 **`.tar.zst` 全档位** 上领先或追平实测对比工具；在 **`.zip fast`** 压缩速度与体积上仍有微调空间。
- **使用 `hzip` 自带对比矩阵复现**：

```powershell
# 对指定目录执行格式 × 预设档位对比，并导出报告
hzip bench --input ./src --formats zip,7z,tar.zst,tar.gz --presets fast,balanced,ultra --rounds 2 --report bench.md --report bench.html
```
