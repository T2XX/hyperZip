# Benchmark Comparisons

Real-world measured benchmarks comparing **HyperZip (`hzip.exe` 2.0.2)** against the strongest competitor in each track on the same machine and corpus.

> Every number below was measured directly on the test host (each combination is warmed up for 1 round, then averaged over **3 interleaved measured rounds**; compression and extraction use the same methodology). No estimated or third-party-quoted values are included.

---

## 1. Environment & Corpus

| Item | Details |
| :--- | :--- |
| **OS** | Microsoft Windows 11 Pro for Workstations `10.0.22631` (x64) |
| **CPU** | 12th Gen Intel(R) Core(TM) i7-12700H (14 cores / 20 threads hybrid P/E) |
| **RAM** | 31.7 GB |
| **Corpus** | 8× copies of this repo's `crates/` + `docs/` (frozen sample): **1,896 files, 23.27 MB** (`24,401,288` bytes; real source code, Markdown, and configs, with duplicate trees to stress solid deduplication) |
| **Tools** | `HyperZip (hzip.exe) 2.0.2` (`target\release\hzip.exe`, `fat-LTO` + static CRT)<br/>`7-Zip 26.00 (x64)` (`C:\Program Files\7-Zip\7z.exe`, `.zip` size & `.7z` baseline)<br/>`Bandizip 8.03 (x64)` (`C:\Program Files\Bandizip\bz.exe`, `.zip` speed baseline)<br/>`zstd 1.5.7` official win64 (`zstd.exe` + Windows `tar` pipe, `.tar.zst` baseline)<br/>`pigz 2.8` (`pigz.exe` + `zlib.dll` + Windows `tar` pipe, `.tar.gz` baseline)<br/>`WinRAR 7.30 (x64)` (`C:\Program Files\WinRAR\Rar.exe`, cross-format reference) |
| **Binary Size** | `hzip.exe`: **8.71 MB** (`9,136,128` bytes, static CRT)<br/>`7z.exe` + `7z.dll`: **0.55 MB + 1.82 MB = 2.37 MB**<br/>Bandizip `bz.exe` + `ark.x64.dll`: **0.60 MB + 2.90 MB = 3.50 MB**<br/>`zstd.exe`: **1.53 MB**<br/>`pigz.exe` + `zlib.dll`: **0.41 MB + 0.09 MB = 0.50 MB**<br/>`Rar.exe`: **0.78 MB** |

> Note: stock **7-Zip 26.00** supports `.zst` read-only (`K` flag) and cannot create `.tar.zst`, so `.tar.zst` is compared against official `zstd 1.5.7` + `tar` pipe and `.tar.gz` against `pigz 2.8` + `tar` pipe.

---

## 2. `.zip` (HyperZip vs 7-Zip vs Bandizip)

| Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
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

**Takeaways**:
- **Extraction**: `hzip` is the fastest across all tools (216–226 ms), ~**2.3×–2.4× faster** than `Bandizip 8.03` (500–539 ms) and ~**3.7×–3.9× faster** than `7-Zip 26.00` (814–852 ms).
- **Compression speed**: `hzip` takes 66.3 / 93.2 / 106.2 ms (219–351 MB/s), faster than `Bandizip` at every matched level (154.4 / 170.9 / 207.8 ms, ~**1.8×–2.3×**), and ~**2.2× / 3.6× / 16.2×** faster than `7-Zip` at matched levels.
- **Compression ratio**: `7-Zip` still produces the smallest archive at all three levels; `hzip` beats `Bandizip` at every level (~**22.8%** smaller at `fast`, ~**1.5%** at `balanced`, ~**1.4%** at `ultra`); compared with `7-Zip`, `hzip` is ~**3.6% / 1.0% / 1.4%** larger at matched levels.
- **Measurement variance**: host load/temperature can shift overall timings by roughly ±10% between runs; horizontal comparisons rely on the same interleaved run.

---

## 3. `.7z` (HyperZip vs 7-Zip)

| Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | **1,073.7 KB** | **4.51%** | 329.2 ms | 70.7 MB/s | **303.8 ms** | **76.6 MB/s** |
| **7-Zip 26.00** | `mx=1` | 4,710.8 KB | 19.77% | **290.2 ms** | **80.2 MB/s** | 704.1 ms | 33.0 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 574.7 KB | 2.41% | **1,648.8 ms** | **14.1 MB/s** | **283.9 ms** | **82.0 MB/s** |
| **7-Zip 26.00** | `mx=5` | **515.2 KB** | **2.16%** | 3,910.8 ms | 6.0 MB/s | 687.6 ms | 33.8 MB/s |
| **HyperZip (`hzip`)** | `ultra` | 539.2 KB | 2.26% | **2,772.1 ms** | **8.4 MB/s** | **292.5 ms** | **79.6 MB/s** |
| **7-Zip 26.00** | `mx=9` | **504.0 KB** | **2.12%** | 4,911.8 ms | 4.7 MB/s | 706.4 ms | 32.9 MB/s |

**Takeaways**:
- **Compression ratio**: `7-Zip` still produces the smallest archive at `balanced` / `ultra`; `hzip` is ~59.5 KB (~11.5%) and ~35.2 KB (~7.0%) larger respectively. At `fast`, `hzip` reaches 4.51% with solid deduplication, far smaller than `7-Zip mx=1` at 19.77%.
- **Extraction**: `hzip` takes 284–304 ms, ~**2.3×–2.4× faster** than `7-Zip` (688–706 ms).
- **Compression**: `balanced` is ~**2.4× faster** than `7-Zip mx=5` (1,649 vs 3,911 ms) and `ultra` ~**1.8× faster** than `mx=9` (2,772 vs 4,912 ms); `fast` is slightly slower than `mx=1` (329 vs 290 ms, ~13%).

---

## 4. `.tar.zst` (HyperZip vs official zstd 1.5.7 + tar)

| Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 807.0 KB | 3.39% | 159.7 ms | 145.7 MB/s | **272.3 ms** | **85.5 MB/s** |
| **zstd 1.5.7 + tar** | `-3` | **728.8 KB** | **3.06%** | **138.9 ms** | **167.5 MB/s** | 541.1 ms | 43.0 MB/s |
| **HyperZip (`hzip`)** | `balanced` | **622.0 KB** | **2.61%** | 174.0 ms | 133.8 MB/s | **256.6 ms** | **90.7 MB/s** |
| **HyperZip (`hzip`)** | `ultra` | **534.8 KB** | **2.24%** | 1,679.0 ms | 13.9 MB/s | **242.6 ms** | **95.9 MB/s** |
| **zstd 1.5.7 + tar** | `-19` | 535.8 KB | 2.25% | **1,548.8 ms** | **15.0 MB/s** | 533.0 ms | 43.7 MB/s |

**Takeaways**:
- **`fast`**: with adaptive-window LDM enabled, `hzip fast` reaches 807.0 KB (3.39%) in 159.7 ms — close to official `zstd -3 --long=27` (138.9 ms / 728.8 KB) — while extracting ~**2.0×** faster (272.3 vs 541.1 ms).
- **`balanced`**: `hzip` reaches **622.0 KB (2.61%)** in 174.0 ms — ~**14.7%** smaller than `zstd -3` — and extracts ~**2.1×** faster.
- **`ultra`**: `hzip` (534.8 KB) matches and slightly beats `zstd -19` (535.8 KB), compresses within ~8% of its time, and extracts ~**2.2×** faster (242.6 vs 533.0 ms).
- **Extraction**: `hzip` takes 243–272 ms across all levels, ~**2.0×–2.2× faster** than `zstd + tar` (533–541 ms).

---

## 5. `.tar.gz` (HyperZip vs pigz 2.8 + tar)

| Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **HyperZip (`hzip`)** | `fast` | 5,870.4 KB | 24.64% | **202.6 ms** | **114.8 MB/s** | 288.0 ms | 80.8 MB/s |
| **HyperZip (`hzip`)** | `balanced` | 5,471.9 KB | 22.96% | 224.5 ms | 103.7 MB/s | 281.7 ms | 82.6 MB/s |
| **pigz 2.8 + tar** | `-6` | 5,468.0 KB | 22.95% | 203.6 ms | 114.3 MB/s | 580.7 ms | 40.1 MB/s |
| **HyperZip (`hzip`)** | `ultra` | **5,394.6 KB** | **22.64%** | 251.1 ms | 92.7 MB/s | **280.0 ms** | **83.1 MB/s** |

**Takeaways**:
- **Compression speed & ratio**: `hzip fast` (202.6 ms) ties `pigz -6` (203.6 ms); `hzip balanced` (224.5 ms / 5,471.9 KB) matches `pigz -6` on size (5,468.0 KB) while ~10% slower; `hzip ultra` (5,394.6 KB, 251.1 ms) produces the smallest archive, ~**1.3%** smaller than `pigz -6`.
- **Extraction**: `hzip` takes 280–288 ms, ~**2.0×–2.1× faster** than `pigz + tar` (580.7 ms).

---

## 6. Cross-Format (WinRAR 7.30 RAR5 solid vs HyperZip `.7z` / `.tar.zst`)

| Format | Tool | Level | Archive Size | Ratio | Compress | Speed | Extract | Speed |
| :--- | :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`.rar`** | **WinRAR 7.30 (RAR5 solid)** | `m1` | 1,275.4 KB | 5.35% | 444.0 ms | 52.4 MB/s | 960.3 ms | 24.2 MB/s |
| **`.rar`** | **WinRAR 7.30 (RAR5 solid)** | `m3` | 1,055.6 KB | 4.43% | 725.7 ms | 32.1 MB/s | 893.7 ms | 26.0 MB/s |
| **`.rar`** | **WinRAR 7.30 (RAR5 solid)** | `m5` | 1,030.4 KB | 4.32% | 967.8 ms | 24.0 MB/s | 913.2 ms | 25.5 MB/s |
| **`.7z`** | **HyperZip (`hzip`)** | `fast` | 1,073.7 KB | 4.51% | 329.2 ms | 70.7 MB/s | 303.8 ms | 76.6 MB/s |
| **`.7z`** | **HyperZip (`hzip`)** | `balanced` | 574.7 KB | 2.41% | 1,648.8 ms | 14.1 MB/s | 283.9 ms | 82.0 MB/s |
| **`.7z`** | **HyperZip (`hzip`)** | `ultra` | 539.2 KB | 2.26% | 2,772.1 ms | 8.4 MB/s | 292.5 ms | 79.6 MB/s |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `fast` | 807.0 KB | 3.39% | **159.7 ms** | **145.7 MB/s** | 272.3 ms | 85.5 MB/s |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `balanced` | 622.0 KB | 2.61% | 174.0 ms | 133.8 MB/s | 256.6 ms | 90.7 MB/s |
| **`.tar.zst`** | **HyperZip (`hzip`)** | `ultra` | **534.8 KB** | **2.24%** | 1,679.0 ms | 13.9 MB/s | **242.6 ms** | **95.9 MB/s** |

**Takeaways**:
- **Compression ratio**: `hzip .7z balanced` / `ultra` (574.7 / 539.2 KB) are ~**44% / 48%** smaller than `WinRAR m5` (1,030.4 KB); `hzip .tar.zst ultra` (534.8 KB) is the smallest overall, and even `hzip .tar.zst fast` (807.0 KB) is smaller than `WinRAR m5`.
- **Compression speed**: `hzip .tar.zst balanced` takes only 174.0 ms — ~**5.6× faster** than `WinRAR m5` (967.8 ms) while being ~39.6% smaller; `hzip .7z fast` (329.2 ms) is both faster and smaller than `WinRAR m1` (444.0 ms / 1,275.4 KB); `hzip .7z balanced` / `ultra` compress slower than `WinRAR m5`.
- **Extraction**: `WinRAR` takes 894–960 ms, `hzip .7z` takes 284–304 ms (~**3.0×–3.2×** faster), and `hzip .tar.zst` takes 243–272 ms (~**3.3×–3.8×** faster).
- **Conclusion**: on this source corpus with duplicate trees, `hzip .tar.zst` (`fast` / `balanced`) leads RAR5 solid across compression speed, extraction speed, and size; `.7z` leads clearly on peak ratio and extraction speed.

---

## 7. Methodology Limitations

The numbers above serve as a same-condition reference rather than an across-the-board ranking for every workload:

- **Duplicate corpus favors solid deduplication**: the corpus consists of 8 copies of `crates/` + `docs/`, which amplifies default solid/LDM deduplication advantages (e.g. `.7z fast` vs non-solid `7-Zip mx=1`, and `.tar.zst balanced` vs `zstd -3`). Gaps narrow substantially on non-duplicate data.
- **Pipeline overhead**: `.tar.zst` and `.tar.gz` baselines run through Windows `tar | zstd/pigz` pipelines, which include `cmd.exe`, anonymous pipe, and single-threaded `bsdtar` write overhead. Extraction speedups reflect the CLI pipeline rather than raw decoder speed alone.
- **Non-identical presets**: `zstd` was tested only at `-3` and `-19` (not `-1`/`-9`), `pigz` only at `-6` (not `-3`/`-9`), and tools differ in default threading and metadata preservation.
- **Small warm-cache sample**: at 23.27 MB with 1 warmup round, the entire corpus resides in the OS page cache. Cold disk I/O, non-duplicate real projects, single large files (≥100 MiB), encrypted archives, and peak RAM usage are not covered.

---

## 8. Summary & Reproducing Locally

- **Overall**: on this 23.27 MB source corpus, HyperZip 2.0.2 leads on **`.zip`** compression speed (1.8×–2.3× faster than Bandizip, **16.2×** faster than 7-Zip `mx=9`) and extraction (2.3×–2.4× faster than Bandizip, 3.7×–3.9× faster than 7-Zip). On **`.7z`**, `balanced`/`ultra` compress 1.8×–2.4× faster and extract 2.3×–2.4× faster than 7-Zip. On **`.tar.zst`**, `balanced` is ~14.7% smaller than official `zstd -3`, `ultra` matches `zstd -19`, and extraction is ~2.0×–2.2× faster across all levels. On **`.tar.gz`**, `balanced` matches `pigz -6` on size (~10% slower to compress) and extracts ~2.0×–2.1× faster.
- **Reproducing the competitor commands** (corpus directory denoted `corpus`):

```powershell
# HyperZip
hzip a out.zip corpus --preset balanced
hzip a out.7z corpus --preset balanced
hzip a out.tar.zst corpus --preset balanced
hzip a out.tar.gz corpus --preset balanced

# Bandizip (.zip speed baseline)
bz c -l:1 -r -y out.zip corpus
bz c -l:5 -r -y out.zip corpus
bz c -l:9 -r -y out.zip corpus

# 7-Zip (.zip size & .7z baseline)
7z a -mx=1 out.zip corpus
7z a -mx=5 out.zip corpus
7z a -mx=9 out.zip corpus
7z a -mx=1 out.7z corpus
7z a -mx=5 out.7z corpus
7z a -mx=9 out.7z corpus

# Official zstd (.tar.zst baseline)
tar -cf - corpus | zstd -T0 --long=27 -3 -o out.tar.zst -f
tar -cf - corpus | zstd -T0 --long=27 -19 -o out.tar.zst -f

# pigz (.tar.gz baseline)
tar -cf - corpus | pigz -6 > out.tar.gz

# WinRAR (cross-format reference)
rar a -r -s -m1 out.rar corpus
rar a -r -s -m3 out.rar corpus
rar a -r -s -m5 out.rar corpus
```
