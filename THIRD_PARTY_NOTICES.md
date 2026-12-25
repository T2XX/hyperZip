# Third-Party Notices

HyperZip's own source code is licensed under the **MIT + No Capture License (`MITNC-1.1`)** — see [LICENSE](./LICENSE).
Third-party components bundled with or statically linked into HyperZip remain under their respective licenses and are not governed by `MITNC-1.1`.

---

## NSIS / Inno Setup parser crates

- `nsis` (aliased as `nsis-parser`): Apache License 2.0, © the `nsis` crate contributors.
- `inno`: MIT OR Apache-2.0, © Russell Banks and the `inno` crate contributors.
- `lzma-rust2` (test-only writer for LZMA2 fixtures): MIT OR Apache-2.0, © the `lzma-rust2` contributors.

## UnRAR (`unrar` / `unrar_sys` / `libunrar`)

HyperZip uses `unrar` (which statically links RARLAB's C++ `libunrar`) exclusively for **read-only** browsing and extraction of `.rar` archives.
It does **not** implement or support creating `.rar` archives.

```text
 ******    *****   ******   UnRAR - free utility for RAR archives
 **   **  **   **  **   **  ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
 ******   *******  ******    License for use and distribution of
 **   **  **   **  **   **   ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
 **   **  **   **  **   **         FREE portable version
                                   ~~~~~~~~~~~~~~~~~~~~~

      The source code of UnRAR utility is freeware. This means:

   1. All copyrights to RAR and the utility UnRAR are exclusively
      owned by the author - Alexander Roshal.

   2. UnRAR source code may be used in any software to handle
      RAR archives without limitations free of charge, but cannot be
      used to develop RAR (WinRAR) compatible archiver and to
      re-create RAR compression algorithm, which is proprietary.
      Distribution of modified UnRAR source code in separate form
      or as a part of other software is permitted, provided that
      full text of this paragraph, starting from "UnRAR source code"
      words, is included in license, or in documentation if license
      is not available, and in source code comments of resulting package.

   3. The UnRAR utility may be freely distributed. It is allowed
      to distribute UnRAR inside of other software packages.

   4. THE RAR ARCHIVER AND THE UnRAR UTILITY ARE DISTRIBUTED "AS IS".
      NO WARRANTY OF ANY KIND IS EXPRESSED OR IMPLIED.  YOU USE AT 
      YOUR OWN RISK. THE AUTHOR WILL NOT BE LIABLE FOR DATA LOSS, 
      DAMAGES, LOSS OF PROFITS OR ANY OTHER KIND OF LOSS WHILE USING
      OR MISUSING THIS SOFTWARE.

   5. Installing and using the UnRAR utility signifies acceptance of
      these terms and conditions of the license.

   6. If you don't agree with terms of the license you must remove
      UnRAR files from your storage devices and cease to use the
      utility.

      Thank you for your interest in RAR and UnRAR.


                                            Alexander L. Roshal
```

---

## libdeflater / libdeflate

- `libdeflater` and `libdeflate-sys` Rust bindings: Apache License 2.0, © Adam Kewley and the `libdeflater` contributors.
- Bundled `libdeflate` C library (statically linked for parallel ZIP Deflate compression): MIT license, Copyright 2016 Eric Biggers, Copyright 2024 Google LLC.

## mimalloc (`mimalloc` / `libmimalloc-sys`)

HyperZip statically links Microsoft's `mimalloc` allocator (via the `mimalloc` / `libmimalloc-sys` crates, MIT license) as the global allocator for the GUI and CLI binaries.
Copyright (c) Microsoft Corporation. MIT license (and crate bindings © Octavian Oncescu, MIT).

---

## LZMA SDK 26.00 (`hyperzip-lzma2-sys`)

HyperZip includes a minimal C subset of Igor Pavlov's **LZMA SDK 26.00** (`crates/hyperzip-lzma2-sys/c/`) for native multithreaded LZMA2 compression (`Lzma2Enc` / `LzFindMt` / `MtCoder`) and decompression (`Lzma2Dec`) inside `.7z` archives.
The LZMA SDK is released into the **Public Domain**.

---

## LZMS Decompression (`.wim` / `.esd`)

LZMS decompression on Windows is handled by the operating system's built-in Compression API (`cabinet.dll`, `COMPRESS_ALGORITHM_LZMS | COMPRESS_RAW`).
No third-party LGPL LZMS library is bundled or statically linked into HyperZip.
