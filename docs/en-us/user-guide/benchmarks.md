# Benchmark Comparisons

Real-world measured benchmarks comparing **HyperZip (`hzip.exe` 2.0.0)** against widely used Windows archivers on the same machine and corpus.

> Every number below was measured directly on the test host (**2-round average**, except PowerShell which ran 1 round due to duration). No estimated or third-party-quoted values are included.

---

## 1. Environment & Corpus

| Item | Details |
| :--- | :--- |
| **OS** | Microsoft Windows 11 Pro for Workstations `10.0.22631` (x64) |
| **CPU** | 12th Gen Intel(R) Core(TM) i7-12700H (14 cores / 20 threads hybrid P/E) |
| **RAM** | 31.7 GB |
| **Corpus** | 8× copies of this repo's `crates/` + `docs/`: **1,872 files, 21.93 MB** (`22,990,632` bytes; real source code, Markdown, and configs, with duplicate trees to stress solid deduplication) |
| **Tools** | `HyperZip (hzip.exe) 2.0.0` (`target\release\hzip.exe`)<br/>`7-Zip 26.00 (x64)` (`C:\Program Files\7-Zip\7z.exe`)<br/>`Windows bsdtar 3.7.7` (`libarchive 3.7.7` + `libzstd 1.5.4` + `zlib 1.2.5.f-ipp`)<br/>`PowerShell Compress-Archive / Expand-Archive` (`Optimal`) |
| **Binary Size** | `hzip.exe`: **8.74 MB** (static CRT)<br/>`7z.exe` + `7z.dll`: **0.55 MB + 1.82 MB = 2.37 MB** |

> Note: stock **7-Zip 26.00** supports `.zst` read-only (`K` flag) and cannot create `.tar.zst`, so `.tar.zst` and `.tar.gz` are compared against Windows built-in `bsdtar 3.7.7`.

---

## 2. `.zip` (HyperZip vs 7-Zip vs PowerShell)

| Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 8,510.6 KB | 37.91% | 379 ms | 57.9 MB/s | **317 ms** | **69.2 MB/s** |
| **7-Zip 26.00** | `mx=1` | **6,376.5 KB** | **28.40%** | **188 ms** | **116.8 MB/s** | 941 ms | 23.3 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 6,192.3 KB | 27.58% | **426 ms** | **51.5 MB/s** | **367 ms** | **59.8 MB/s** |
| **7-Zip 26.00** | `mx=5` | **6,104.4 KB** | **27.19%** | 463 ms | 47.3 MB/s | 1,002 ms | 21.9 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 6,154.0 KB | 27.41% | **567 ms** | **38.7 MB/s** | **347 ms** | **63.1 MB/s** |
| **7-Zip 26.00** | `mx=9` | **6,030.7 KB** | **26.86%** | 2,102 ms | 10.4 MB/s | 930 ms | 23.6 MB/s |
| **PowerShell** | `Optimal` | 6,108.6 KB | 27.21% | 19,950 ms | 1.1 MB/s | 19,183 ms | 1.1 MB/s |

**Takeaways**:
- **Extraction**: `hzip`'s `memmap2` + Rayon central-directory parallel extractor is **2.7×–3.0× faster** than `7-Zip 26.00`, and **50×+ faster** than PowerShell `Expand-Archive`.
- **Compression**: `balanced` slightly edges `7-Zip mx=5` (426 ms vs 463 ms); `ultra` is **3.7× faster** than `7-Zip mx=9` (567 ms vs 2,102 ms) at ~2% larger output.
- **Room to tune**: `fast` (Deflate level 1) produces a noticeably larger archive (`37.91%`) and runs slower than `7-Zip mx=1` (`28.40%` / `188 ms`).

---

## 3. `.7z` (HyperZip vs 7-Zip)

| Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 4,649.0 KB | 20.71% | 291 ms | 75.5 MB/s | **842 ms** | **26.0 MB/s** |
| **7-Zip 26.00** | `mx=1` | **4,416.1 KB** | **19.67%** | **283 ms** | **77.4 MB/s** | 922 ms | 23.8 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 490.6 KB | 2.19% | 4,621 ms | 4.7 MB/s | **629 ms** | **34.8 MB/s** |
| **7-Zip 26.00** | `mx=5` | **484.3 KB** | **2.16%** | **4,173 ms** | **5.3 MB/s** | 689 ms | 31.8 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 480.1 KB | 2.14% | **5,236 ms** | **4.2 MB/s** | **566 ms** | **38.7 MB/s** |
| **7-Zip 26.00** | `mx=9` | **473.8 KB** | **2.11%** | 6,586 ms | 3.3 MB/s | 853 ms | 25.7 MB/s |

**Takeaways**:
- With solid block compression and type-cluster sorting enabled, `hzip` reaches virtually the same `.7z` compression ratio as `7-Zip 26.00` (within **6.3 KB** on both `balanced` and `ultra`).
- **Extraction beats `7-Zip 26.00` at every preset** (`+9%` at `fast`/`balanced`, **`+51%`** at `ultra`).
- **`ultra` compression** is **26% faster** than `7-Zip mx=9` (5,236 ms vs 6,586 ms); `fast` and `balanced` are in the same ballpark.

---

## 4. `.tar.zst` & `.tar.gz` (HyperZip vs Windows bsdtar)

| Format | Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `fast` | **5,035.1 KB** | **22.43%** | **207 ms** | **106.0 MB/s** | **633 ms** | **34.6 MB/s** |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `balanced` | **914.3 KB** | **4.07%** | **225 ms** | **97.4 MB/s** | **529 ms** | **41.5 MB/s** |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `ultra` | **503.0 KB** | **2.24%** | 2,048 ms | 10.7 MB/s | **645 ms** | **34.0 MB/s** |
| **`.tar.zst`** | **Windows bsdtar** | `default` | 5,084.5 KB | 22.65% | 282 ms | 77.9 MB/s | 719 ms | 30.5 MB/s |
| **`.tar.gz`** | **HyperZip (`hzip`)** | `balanced` | **5,049.0 KB** | **22.49%** | **823 ms** | **26.6 MB/s** | 693 ms | 31.6 MB/s |
| **`.tar.gz`** | **Windows bsdtar** | `default` | 5,108.9 KB | 22.76% | 902 ms | 24.3 MB/s | **666 ms** | **32.9 MB/s** |

**Takeaways**:
- `.tar.zst` is **HyperZip's strongest overall sweet spot**: `balanced` finishes in **225 ms (97.4 MB/s)** at **914.3 KB (4.07%)** — faster and **5.5× smaller** than `bsdtar default`, and **18×+ faster** than `7-Zip 7z mx=5` while staying under 1 MB.
- `.tar.gz` compression is slightly faster and smaller than Windows `bsdtar`, with roughly equal extraction speed.

---

## 5. Summary & Reproducing Locally

- **Overall**: on this 21.93 MB source corpus, HyperZip matches or beats the tested tools on **`.zip` extraction**, **`.zip ultra` compression**, **`.7z` extraction & `ultra` compression**, and all **`.tar.zst`** presets. **`.zip fast`** compression speed/ratio remains the clearest tuning target.
- **Reproduce with the built-in benchmark matrix**:

```powershell
hzip bench --input ./src --formats zip,7z,tar.zst,tar.gz --presets fast,balanced,ultra --rounds 2 --report bench.md --report bench.html
```
