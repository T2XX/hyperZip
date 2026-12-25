#![no_main]

use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::security::{sanitize_archive_path, SecurityPolicy};
use hyperzip_core::HyperEngine;
use libfuzzer_sys::fuzz_target;
use std::path::Path;

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }

    // 1. Fuzz Zip Slip path sanitizer
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = sanitize_archive_path(s, Path::new("C:/sandbox"), &SecurityPolicy::default());
    }

    // 2. Fuzz archive header parsers across formats based on selector byte
    let exts = [
        "zip", "7z", "tar", "tar.gz", "tar.zst", "tar.br", "tar.lz4", "cab", "ar", "cpio", "rpm",
        "iso", "wim", "esd", "swm", "msi", "exe", "dmg", "vhd", "vhdx", "lzh",
    ];
    let ext = exts[(data[0] as usize) % exts.len()];
    if let Ok(tmp) = tempfile::tempdir() {
        let path = tmp.path().join(format!("input.{ext}"));
        if std::fs::write(&path, &data[1..]).is_ok() {
            let _ = HyperEngine::list(&path, EncodingChoice::Auto, None, false);
        }
    }
});
