//! Adaptive Compression Strategy (Smart Engine):
//! - Smart Store: auto-detect incompressible media/archives by extension, magic bytes, & Shannon entropy
//! - Type-Clustered Solid Sorting: group files by type/extension/size to boost LZMA2 solid ratio

use std::path::{Path, PathBuf};

/// Pre-compressed / high-entropy extensions that gain negligible compression and should use `Store`.
const INCOMPRESSIBLE_EXTENSIONS: &[&str] = &[
    // Images
    "jpg", "jpeg", "png", "webp", "gif", "avif", "heic", "heif", "jxl", // Video
    "mp4", "mkv", "avi", "mov", "webm", "m4v", "flv", "wmv", "ts", "m2ts", // Audio
    "mp3", "aac", "ogg", "opus", "flac", "m4a", "wma",
    // Archives & Compressed containers
    "zip", "7z", "rar", "gz", "tgz", "zst", "tzst", "xz", "txz", "bz2", "tbz2", "lz4", "cab", "br",
    "lzh", "deb", "rpm", "apk", "ipa", "jar", "war", "dmg",
    // Documents & Fonts already deflate/brotli compressed
    "pdf", "docx", "xlsx", "pptx", "odt", "ods", "epub", "woff", "woff2",
];

/// Input file item queued for compression.
#[derive(Debug, Clone)]
pub struct InputFile {
    pub disk_path: PathBuf,
    pub archive_path: String,
    pub size: u64,
    pub is_dir: bool,
}

/// Decide whether a file should automatically switch to `Store` (Smart Store).
/// Checks extension, magic header bytes, and Shannon entropy of a 4KB sample.
pub fn should_smart_store(path: &Path, sample: Option<&[u8]>) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if INCOMPRESSIBLE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(ext))
        {
            return true;
        }
    }

    if let Some(bytes) = sample {
        if has_compressed_magic(bytes) {
            return true;
        }
        // Only apply entropy heuristic if we have enough bytes (>= 1024)
        if bytes.len() >= 1024 && shannon_entropy(bytes) > 7.88 {
            return true;
        }
    }

    false
}

/// Probe the first 4 KiB of a file on disk to determine Smart Store eligibility.
pub fn should_smart_store_file(path: &Path) -> bool {
    if should_smart_store(path, None) {
        return true;
    }
    if let Ok(mut f) = std::fs::File::open(path) {
        use std::io::Read;
        let mut buf = [0u8; 4096];
        if let Ok(n) = f.read(&mut buf) {
            return should_smart_store(path, Some(&buf[..n]));
        }
    }
    false
}

fn has_compressed_magic(b: &[u8]) -> bool {
    if b.len() < 4 {
        return false;
    }
    // JPEG
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return true;
    }
    // PNG
    if b.len() >= 8 && b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return true;
    }
    // GIF
    if b.starts_with(b"GIF8") {
        return true;
    }
    // WebP (RIFF....WEBP)
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return true;
    }
    // ZIP / 7z / GZ / ZSTD / XZ / BZ2 / RAR / LZ4
    if b.starts_with(b"PK\x03\x04")
        || (b.len() >= 6 && b.starts_with(b"7z\xBC\xAF\x27\x1C"))
        || b.starts_with(&[0x1F, 0x8B])
        || b.starts_with(&[0x28, 0xB5, 0x2F, 0xFD])
        || (b.len() >= 6 && b.starts_with(b"\xFD7zXZ\x00"))
        || b.starts_with(b"BZh")
        || b.starts_with(b"Rar!")
        || b.starts_with(&[0x04, 0x22, 0x4D, 0x18])
    {
        return true;
    }
    // MKV/WebM (EBML)
    if b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return true;
    }
    // MP4 / MOV (`ftyp` at offset 4)
    if b.len() >= 8 && &b[4..8] == b"ftyp" {
        return true;
    }
    // FLAC / OGG / ID3 (MP3) / WOFF2
    if b.starts_with(b"fLaC")
        || b.starts_with(b"OggS")
        || b.starts_with(b"ID3")
        || b.starts_with(b"wOF2")
    {
        return true;
    }
    false
}

/// Calculate Shannon entropy in bits per byte (`0.0..=8.0`).
pub fn shannon_entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    for &byte in data {
        counts[byte as usize] += 1;
    }
    let len = data.len() as f64;
    let mut entropy = 0.0f64;
    for &c in &counts {
        if c > 0 {
            let p = (c as f64) / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

/// Semantic cluster priority for solid-mode dictionary grouping (PRD Section 4.2.3).
fn file_cluster_group(path: &Path) -> u8 {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        // Group 0: Source code
        "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs" | "go" | "java" | "kt" | "py" | "js"
        | "ts" | "tsx" | "jsx" | "swift" | "zig" | "lua" | "rb" | "php" | "sh" | "ps1" | "bat" => 0,
        // Group 1: Markup, config, text, logs
        "txt" | "md" | "json" | "toml" | "yaml" | "yml" | "xml" | "html" | "htm" | "css"
        | "scss" | "svg" | "csv" | "ini" | "cfg" | "conf" | "log" | "sql" => 1,
        // Group 2: Executables & native binaries (PE/DLL/OBJ share x86/ARM code patterns)
        "exe" | "dll" | "sys" | "so" | "dylib" | "lib" | "a" | "o" | "obj" | "pdb" | "wasm" => 2,
        // Group 3: Uncompressed assets & databases
        "bmp" | "tga" | "wav" | "raw" | "dds" | "fbx" | "stl" | "gltf" | "db" | "sqlite" => 3,
        // Group 4: Already compressed media/archives (placed at the end of solid stream)
        e if INCOMPRESSIBLE_EXTENSIONS.contains(&e) => 5,
        // Group 5: General / unknown
        _ => 4,
    }
}

/// Sort files by semantic type cluster + extension + filename to maximize LZMA2/Zstd solid dictionary hits.
pub fn cluster_files_for_solid(files: &mut [InputFile]) {
    files.sort_by(|a, b| {
        // Directories first
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| file_cluster_group(&a.disk_path).cmp(&file_cluster_group(&b.disk_path)))
            .then_with(|| {
                let ext_a = a
                    .disk_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let ext_b = b
                    .disk_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                ext_a.cmp(&ext_b)
            })
            .then_with(|| {
                // Group similar base names together (e.g. chunk.001, chunk.002 across dirs)
                let name_a = a
                    .archive_path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&a.archive_path);
                let name_b = b
                    .archive_path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&b.archive_path);
                name_a.cmp(name_b)
            })
            .then_with(|| a.archive_path.cmp(&b.archive_path))
    });
}
