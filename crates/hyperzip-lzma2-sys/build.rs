fn main() {
    let mut build = cc::Build::new();
    build
        .include("c")
        .file("c/7zStream.c")
        .file("c/Alloc.c")
        .file("c/CpuArch.c")
        .file("c/LzFind.c")
        .file("c/LzFindMt.c")
        .file("c/LzFindOpt.c")
        .file("c/MtCoder.c")
        .file("c/MtDec.c")
        .file("c/Threads.c")
        .file("c/LzmaEnc.c")
        .file("c/LzmaDec.c")
        .file("c/Lzma2Enc.c")
        .file("c/Lzma2Dec.c")
        .file("c/hyperzip_lzma2.c")
        .warnings(false);

    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("msvc") {
        build.flag("/O2");
        // Match workspace static CRT if enabled via RUSTFLAGS
        let rustflags = std::env::var("RUSTFLAGS").unwrap_or_default();
        if rustflags.contains("+crt-static") {
            build.static_crt(true);
        }
    } else {
        build.flag("-O3");
        build.define("_7ZIP_ST", None);
    }

    build.compile("hyperzip_lzma2");

    for name in [
        "c/hyperzip_lzma2.h",
        "c/hyperzip_lzma2.c",
        "c/Lzma2Enc.c",
        "c/Lzma2Dec.c",
    ] {
        println!("cargo:rerun-if-changed={name}");
    }
}
