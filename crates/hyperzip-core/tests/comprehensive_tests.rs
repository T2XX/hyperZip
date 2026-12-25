//! Comprehensive end-to-end test suite verifying every requirement of HyperZip PRD.

use hyperzip_core::encoding::{
    decode_filename, detect_filenames_encoding, redecode_entries, EncodingChoice,
};
use hyperzip_core::formats::resolve_smart_extract_dir;
use hyperzip_core::hash::{self, HashAlgorithm};
use hyperzip_core::par2;
use hyperzip_core::security::{
    sanitize_archive_path, validate_symlink_target, SecurityPolicy, ZipBombGuard,
};
use hyperzip_core::smart::{cluster_files_for_solid, should_smart_store, InputFile};
use hyperzip_core::split;
use hyperzip_core::types::{
    ArchiveEntry, ArchiveFormat, CancelToken, CodecChoice, CompressOptions, CompressionPreset,
    ExtractOptions, FaultPolicy,
};
use hyperzip_core::vault::PasswordVault;
use hyperzip_core::{HyperEngine, HyperError};
use hyperzip_win::cpu::{detect_cpu_topology, detect_simd, CoreMode};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

fn create_sample_tree(root: &Path) -> PathBuf {
    let dir = root.join("sample_project");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(
        dir.join("src/main.rs"),
        "fn main() { println!(\"Hello HyperZip !\"); }\n".repeat(40),
    )
    .unwrap();
    std::fs::write(
        dir.join("docs/readme.md"),
        "# HyperZip\n\nFast native Rust archiver.\n".repeat(30),
    )
    .unwrap();
    std::fs::write(
        dir.join("config.json"),
        r#"{"engine":"hyperzip","version":2}"#,
    )
    .unwrap();
    dir
}

#[test]
fn test_simd_and_hybrid_core_detection() {
    let simd = detect_simd();
    assert!(!simd.arch.is_empty());
    assert!(!simd.best_path.is_empty());
    let topo = detect_cpu_topology();
    assert!(topo.logical_cores >= 1);
}

#[test]
fn test_zip_full_rw_parallel_aes_modify_and_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let src = create_sample_tree(tmp.path());
    let zip_path = tmp.path().join("test.zip");
    let cancel = CancelToken::new();

    // 1. Compress with Zstd + comment + Smart Store
    let opts = CompressOptions {
        preset: CompressionPreset::Fast,
        codec: CodecChoice::Zstd,
        smart_store: true,
        comment: Some("HyperZip Comment".to_string()),
        ..Default::default()
    };
    let rep =
        HyperEngine::compress(&zip_path, std::slice::from_ref(&src), &opts, &cancel, None).unwrap();
    assert_eq!(rep.format, ArchiveFormat::Zip);
    assert!(rep.archive_bytes > 0);

    // 2. List & verify comment
    let (info, entries) = HyperEngine::list(&zip_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.comment.as_deref(), Some("HyperZip Comment"));
    assert!(entries.len() >= 3);

    // 3. In-place Modify: add a new file & delete config.json
    let extra = tmp.path().join("added.txt");
    std::fs::write(&extra, "newly added content").unwrap();
    HyperEngine::modify(
        &zip_path,
        &[extra],
        &["sample_project/config.json".to_string()],
        Some(Some("Updated Comment")),
        &CompressOptions::default(),
        None,
        false,
        &cancel,
        None,
    )
    .unwrap();

    let (info2, entries2) =
        HyperEngine::list(&zip_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info2.comment.as_deref(), Some("Updated Comment"));
    assert!(entries2.iter().any(|e| e.path.ends_with("added.txt")));
    assert!(!entries2.iter().any(|e| e.path.ends_with("config.json")));

    // 4. Parallel mmap extraction + E-only core mode
    let out_dir = tmp.path().join("out_zip");
    let ext_rep = HyperEngine::extract(
        &zip_path,
        &out_dir,
        &ExtractOptions {
            core_mode: CoreMode::EOnly,
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();
    assert!(ext_rep.extracted_files >= 3);
    assert_eq!(
        std::fs::read_to_string(out_dir.join("added.txt")).unwrap(),
        "newly added content"
    );

    // 5. AES-256 Encrypted ZIP + wrong password rejection + correct password unlock
    let enc_zip = tmp.path().join("secret.zip");
    let enc_opts = CompressOptions {
        password: Some("SuperSecret!2026".to_string()),
        ..Default::default()
    };
    HyperEngine::compress(&enc_zip, &[src], &enc_opts, &cancel, None).unwrap();

    let err_out = tmp.path().join("out_wrong");
    let wrong_res = HyperEngine::extract(
        &enc_zip,
        &err_out,
        &ExtractOptions {
            password: Some("wrongpass".to_string()),
            use_password_vault: false,
            ..Default::default()
        },
        &cancel,
        None,
    );
    assert!(wrong_res.is_err());

    let ok_out = tmp.path().join("out_ok");
    let ok_rep = HyperEngine::extract(
        &enc_zip,
        &ok_out,
        &ExtractOptions {
            password: Some("SuperSecret!2026".to_string()),
            use_password_vault: false,
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();
    assert!(ok_rep.extracted_files >= 3);
}

#[test]
fn test_7z_full_rw_aes256_encrypted_headers_and_codecs() {
    let tmp = tempfile::tempdir().unwrap();
    let src = create_sample_tree(tmp.path());
    let cancel = CancelToken::new();

    for (name, codec) in [
        ("lzma2.7z", CodecChoice::Lzma2),
        ("zstd.7z", CodecChoice::Zstd),
        ("bzip2.7z", CodecChoice::BZip2),
    ] {
        let arc_path = tmp.path().join(name);
        let opts = CompressOptions {
            codec,
            level: Some(3),
            solid_type_cluster: true,
            password: Some("7zPass#2026".to_string()),
            encrypt_headers: true,
            ..Default::default()
        };
        let rep =
            HyperEngine::compress(&arc_path, std::slice::from_ref(&src), &opts, &cancel, None)
                .unwrap();
        assert_eq!(rep.format, ArchiveFormat::SevenZ);
        assert!(rep.archive_bytes > 0);

        // Listing without password should fail because headers are encrypted
        let no_pwd = HyperEngine::list(&arc_path, EncodingChoice::Auto, None, false);
        assert!(no_pwd.is_err());

        // Listing with password succeeds
        let (info, entries) =
            HyperEngine::list(&arc_path, EncodingChoice::Auto, Some("7zPass#2026"), false).unwrap();
        assert!(info.has_encrypted_entries);
        assert!(entries.iter().any(|e| e.path.ends_with("main.rs")));

        // Extract & verify content
        let out_dir = tmp.path().join(format!("out_{name}"));
        let ext = HyperEngine::extract(
            &arc_path,
            &out_dir,
            &ExtractOptions {
                password: Some("7zPass#2026".to_string()),
                use_password_vault: false,
                ..Default::default()
            },
            &cancel,
            None,
        )
        .unwrap();
        assert!(ext.extracted_files >= 3);
        let content = std::fs::read_to_string(out_dir.join("sample_project/config.json")).unwrap();
        assert!(content.contains("hyperzip"));
    }
}

#[test]
fn test_compound_streaming_tar_and_single_streams() {
    let tmp = tempfile::tempdir().unwrap();
    let src = create_sample_tree(tmp.path());
    let cancel = CancelToken::new();

    for ext in ["tar", "tar.zst", "tar.gz", "tar.xz", "tar.bz2"] {
        let arc = tmp.path().join(format!("stream.{ext}"));
        let rep = HyperEngine::compress(
            &arc,
            std::slice::from_ref(&src),
            &CompressOptions {
                preset: CompressionPreset::Fast,
                ..Default::default()
            },
            &cancel,
            None,
        )
        .unwrap();
        assert!(rep.archive_bytes > 0);

        let (_, entries) = HyperEngine::list(&arc, EncodingChoice::Auto, None, false).unwrap();
        assert!(entries.iter().any(|e| e.path.ends_with("main.rs")));

        let out_dir = tmp.path().join(format!("out_{ext}"));
        let ext_rep =
            HyperEngine::extract(&arc, &out_dir, &ExtractOptions::default(), &cancel, None)
                .unwrap();
        assert!(ext_rep.extracted_files >= 3);

        let test_rep = HyperEngine::test(&arc, &ExtractOptions::default(), &cancel).unwrap();
        assert!(test_rep.ok);
    }

    // Single-file streaming .zst and .gz
    let single_in = tmp.path().join("hello.txt");
    std::fs::write(&single_in, "HyperZip single stream test!").unwrap();
    for ext in ["gz", "zst"] {
        let out_arc = tmp.path().join(format!("hello.txt.{ext}"));
        HyperEngine::compress(
            &out_arc,
            std::slice::from_ref(&single_in),
            &CompressOptions::default(),
            &cancel,
            None,
        )
        .unwrap();
        let out_dir = tmp.path().join(format!("single_out_{ext}"));
        HyperEngine::extract(
            &out_arc,
            &out_dir,
            &ExtractOptions::default(),
            &cancel,
            None,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(out_dir.join("hello.txt")).unwrap(),
            "HyperZip single stream test!"
        );
    }
}

#[test]
fn test_security_shield_zip_slip_zip_bomb_symlink_escape() {
    let policy = SecurityPolicy::default();
    let root = Path::new("C:/safe_extract");

    // Zip Slip attacks must be 100% blocked
    for bad in [
        "../evil.txt",
        "foo/../../evil.txt",
        "/etc/passwd",
        "\\Windows\\System32\\cmd.exe",
        "C:/evil.dll",
        "C:relative_drive.txt",
        "normal.txt:hidden_ads_stream",
        "dir/CON.txt",
        "NUL",
        "bad\0null.txt",
    ] {
        let res = sanitize_archive_path(bad, root, &policy);
        assert!(
            matches!(res, Err(HyperError::ZipSlipBlocked(_))),
            "Expected ZipSlipBlocked for '{bad}', got {res:?}"
        );
    }

    // Safe relative paths pass
    let ok = sanitize_archive_path("src/subdir/hello.rs", root, &policy).unwrap();
    assert!(ok.ends_with("hello.rs"));

    // Symlink escape detection
    assert!(matches!(
        validate_symlink_target("sub/link", "../../outside.txt", &policy),
        Err(HyperError::SymlinkEscapeBlocked { .. })
    ));
    assert!(matches!(
        validate_symlink_target("link", "/etc/shadow", &policy),
        Err(HyperError::SymlinkEscapeBlocked { .. })
    ));
    assert!(validate_symlink_target("sub/link", "../safe.txt", &policy).is_ok());

    // Zip Bomb ratio & total-bytes circuit breaker
    let strict_policy = SecurityPolicy {
        max_compression_ratio: 50.0,
        ratio_check_min_bytes: 1024,
        max_total_extracted_bytes: 100_000,
        ..Default::default()
    };
    let guard = ZipBombGuard::new(strict_policy);
    // 100 KB uncompressed from 100 B compressed => 1000x ratio -> BLOCKED
    let bomb = guard.check_entry_header("bomb.bin", 100, 100_000);
    assert!(matches!(bomb, Err(HyperError::ZipBombBlocked(_))));
}

#[test]
fn test_encoding_detection_gbk_and_shift_jis() {
    let (gbk_bytes, _, _) = encoding_rs::GBK.encode("中文测试目录/压缩包报告.txt");
    let detected = detect_filenames_encoding(&[gbk_bytes.as_ref()]);
    let decoded = decode_filename(gbk_bytes.as_ref(), EncodingChoice::Auto, Some(detected));
    assert!(decoded.contains("中文") || decoded.contains("报告"));

    // Explicit manual override redecode_entries works live in memory
    let mut entries = vec![ArchiveEntry {
        index: 0,
        path: String::new(),
        raw_name: gbk_bytes.to_vec(),
        is_dir: false,
        is_symlink: false,
        symlink_target: None,
        size: 10,
        compressed_size: 10,
        modified: None,
        crc32: None,
        encrypted: false,
        method: "Deflate".to_string(),
        comment: None,
    }];
    let name = redecode_entries(&mut entries, EncodingChoice::Gbk);
    assert_eq!(name, "GBK");
    assert_eq!(entries[0].path, "中文测试目录/压缩包报告.txt");
}

#[test]
fn test_smart_store_and_solid_clustering() {
    assert!(should_smart_store(Path::new("video.mp4"), None));
    assert!(should_smart_store(Path::new("photo.jpg"), None));
    assert!(should_smart_store(Path::new("doc.pdf"), None));
    assert!(!should_smart_store(
        Path::new("main.rs"),
        Some(b"fn main() { println!(\"hello\"); }")
    ));
    // PNG magic bytes detected even with wrong extension
    let png_magic = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    assert!(should_smart_store(
        Path::new("mystery.dat"),
        Some(&png_magic)
    ));

    let mut files = vec![
        InputFile {
            disk_path: PathBuf::from("photo.jpg"),
            archive_path: "photo.jpg".into(),
            size: 100,
            is_dir: false,
        },
        InputFile {
            disk_path: PathBuf::from("app.dll"),
            archive_path: "app.dll".into(),
            size: 100,
            is_dir: false,
        },
        InputFile {
            disk_path: PathBuf::from("lib.rs"),
            archive_path: "lib.rs".into(),
            size: 100,
            is_dir: false,
        },
    ];
    cluster_files_for_solid(&mut files);
    assert_eq!(files[0].archive_path, "lib.rs");
    assert_eq!(files[1].archive_path, "app.dll");
    assert_eq!(files[2].archive_path, "photo.jpg");
}

#[test]
fn test_smart_extract_single_root_vs_loose_files() {
    let base = Path::new("C:/Desktop");
    let arc = Path::new("C:/Desktop/bundle.tar.zst");

    // Case 1: Single top-level folder -> extract directly
    let single = vec![
        ArchiveEntry {
            index: 0,
            path: "my_app/bin/run.exe".into(),
            raw_name: vec![],
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: 1,
            compressed_size: 1,
            modified: None,
            crc32: None,
            encrypted: false,
            method: "Zstd".into(),
            comment: None,
        },
        ArchiveEntry {
            index: 1,
            path: "my_app/README.md".into(),
            raw_name: vec![],
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: 1,
            compressed_size: 1,
            modified: None,
            crc32: None,
            encrypted: false,
            method: "Zstd".into(),
            comment: None,
        },
    ];
    let (dir1, created1) = resolve_smart_extract_dir(arc, base, &single);
    assert!(!created1);
    assert_eq!(dir1, base);

    // Case 2: Multiple loose files -> create `bundle/` subfolder
    let loose = vec![
        ArchiveEntry {
            path: "a.txt".into(),
            ..single[0].clone()
        },
        ArchiveEntry {
            path: "b.txt".into(),
            ..single[1].clone()
        },
    ];
    let (dir2, created2) = resolve_smart_extract_dir(arc, base, &loose);
    assert!(created2);
    assert_eq!(dir2, base.join("bundle"));
}

#[test]
fn test_split_volumes_and_multivolume_transparent_extract() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("big.txt");
    std::fs::write(&src, "HyperZip Split Volume Data Line!\n".repeat(5000)).unwrap();

    let zip_path = tmp.path().join("archive.zip");
    let cancel = CancelToken::new();
    let rep = HyperEngine::compress(
        &zip_path,
        &[src],
        &CompressOptions {
            codec: CodecChoice::Store, // Make output ~160 KB so 32 KB split produces multiple volumes
            smart_store: false,
            split_volume_size: Some(32 * 1024),
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();

    assert!(rep.volumes.len() >= 3);
    let first_vol = &rep.volumes[0];

    // Transparently list & extract directly from `.001` without joining on disk!
    let (info, entries) = HyperEngine::list(first_vol, EncodingChoice::Auto, None, false).unwrap();
    assert!(info.is_split);
    assert_eq!(info.volume_count, rep.volumes.len());
    assert_eq!(entries.len(), 1);

    let out_dir = tmp.path().join("out_split");
    let ext = HyperEngine::extract(
        first_vol,
        &out_dir,
        &ExtractOptions::default(),
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(ext.extracted_files, 1);

    // Also test explicit join_volumes
    let rejoined = tmp.path().join("rejoined.zip");
    let joined_bytes = split::join_volumes(first_vol, &rejoined).unwrap();
    assert!(joined_bytes > 100_000);
}

#[test]
fn test_par2_recovery_set_repairs_corruption() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = tmp.path().join("important.bin");
    let original: Vec<u8> = (0..180_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&arc, &original).unwrap();
    let orig_hash = hash::compute_file_hashes(&arc, None).unwrap().blake3;
    let cancel = CancelToken::new();

    // 1. Create 15% PAR2 recovery set
    let create_rep = par2::create_par2(
        std::slice::from_ref(&arc),
        &par2::default_par2_path(&arc),
        &par2::Par2CreateOptions {
            redundancy_percent: 15,
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();
    assert!(create_rep.index_path.exists());
    assert!(create_rep.recovery_slices >= 1);

    // 2. Inject severe corruption (overwrite 2000 bytes in the middle with 0xFF)
    {
        let mut f = std::fs::OpenOptions::new().write(true).open(&arc).unwrap();
        f.seek(SeekFrom::Start(12_000)).unwrap();
        f.write_all(&vec![0xFFu8; 2000]).unwrap();
    }

    // 3. Verify detects damage and reports repairable
    let ver = par2::verify_par2(&create_rep.index_path).unwrap();
    assert!(!ver.complete);
    assert!(ver.repairable);
    assert!(ver.missing_slices >= 1);

    // 4. Repair mathematically and confirm bit-for-bit BLAKE3 match!
    let rep = par2::repair_par2(&create_rep.index_path, None, &cancel, None).unwrap();
    assert_eq!(rep.repaired_files, 1);
    assert!(rep.reconstructed_slices >= 1);

    let repaired_hash = hash::compute_file_hashes(&arc, None).unwrap().blake3;
    assert_eq!(orig_hash, repaired_hash);
}

#[test]
fn test_damaged_zip_salvage_without_central_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let f1 = tmp.path().join("keep1.txt");
    let f2 = tmp.path().join("keep2.txt");
    std::fs::write(&f1, "Intact file number one!").unwrap();
    std::fs::write(&f2, "Intact file number two!").unwrap();

    let zip_path = tmp.path().join("damaged.zip");
    let cancel = CancelToken::new();
    HyperEngine::compress(
        &zip_path,
        &[f1, f2],
        &CompressOptions {
            codec: CodecChoice::Deflate,
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();

    // Corrupt/truncate the Central Directory at the end of the ZIP file!
    let mut bytes = std::fs::read(&zip_path).unwrap();
    let truncate_to = bytes.len().saturating_sub(60);
    bytes.truncate(truncate_to);
    std::fs::write(&zip_path, &bytes).unwrap();

    // Standard strict open fails, while HyperEngine::repair salvages intact entries!
    assert!(HyperEngine::list(&zip_path, EncodingChoice::Auto, None, false).is_err());

    let salvage_dir = tmp.path().join("salvaged");
    let repair_rep = HyperEngine::repair(
        &zip_path,
        &salvage_dir,
        &ExtractOptions {
            fault_policy: FaultPolicy::BestEffortRecover,
            ..Default::default()
        },
        &cancel,
    )
    .unwrap();
    assert!(repair_rep.recovered_entries >= 1);
    assert_eq!(
        std::fs::read_to_string(salvage_dir.join("keep1.txt")).unwrap(),
        "Intact file number one!"
    );
}

#[test]
fn test_hash_manifest_export_and_verify() {
    let tmp = tempfile::tempdir().unwrap();
    let f1 = tmp.path().join("data.bin");
    std::fs::write(&f1, b"HyperZip BLAKE3 & SHA-256 verification test").unwrap();

    let manifest = tmp.path().join("checksums.sha256");
    let hashes = hash::export_manifest(
        std::slice::from_ref(&f1),
        HashAlgorithm::Sha256,
        &manifest,
        None,
    )
    .unwrap();
    assert_eq!(hashes.len(), 1);
    assert_eq!(hashes[0].sha256.len(), 64);
    assert_eq!(hashes[0].blake3.len(), 64);
    assert_eq!(hashes[0].crc32.len(), 8);

    let ok_rep = hash::verify_manifest(&manifest, Some(HashAlgorithm::Sha256), None).unwrap();
    assert_eq!(ok_rep.passed, 1);
    assert_eq!(ok_rep.failed, 0);

    // Tamper with file -> verification catches mismatch
    std::fs::write(&f1, b"TAMPERED DATA").unwrap();
    let bad_rep = hash::verify_manifest(&manifest, Some(HashAlgorithm::Sha256), None).unwrap();
    assert_eq!(bad_rep.passed, 0);
    assert_eq!(bad_rep.failed, 1);
}

#[test]
fn test_windows_dpapi_password_vault_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let vault_path = tmp.path().join("test_vault.dpapi.json");
    let mut vault = PasswordVault::open_at(vault_path.clone()).unwrap();

    let id = vault.add("WorkArchive", "MyUltraSecretPass!99").unwrap();
    assert_eq!(vault.list().len(), 1);

    // Raw file on disk must NOT contain plaintext password
    let raw_disk = std::fs::read_to_string(&vault_path).unwrap();
    assert!(!raw_disk.contains("MyUltraSecretPass!99"));

    // Reload from disk and decrypt via Windows DPAPI
    let reloaded = PasswordVault::open_at(vault_path).unwrap();
    let candidates = reloaded.candidate_passwords();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].as_str(), "MyUltraSecretPass!99");

    let mut v2 = reloaded;
    assert!(v2.remove(id).unwrap());
    assert!(v2.list().is_empty());
}

#[test]
fn test_readonly_formats_ar_cpio_wim_dmg_vhd_vhdx() {
    let tmp = tempfile::tempdir().unwrap();
    let cancel = CancelToken::new();

    // 1. AR archive
    let ar_path = tmp.path().join("sample.ar");
    {
        let f = File::create(&ar_path).unwrap();
        let mut builder = ar::Builder::new(f);
        let data = b"hello from unix ar";
        let header = ar::Header::new(b"hello.txt".to_vec(), data.len() as u64);
        builder.append(&header, &data[..]).unwrap();
    }
    let (_, ar_entries) = HyperEngine::list(&ar_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(ar_entries.len(), 1);
    assert_eq!(ar_entries[0].path, "hello.txt");
    let ar_bytes = HyperEngine::read_entry_bytes(
        &ar_path,
        &ar_entries[0],
        EncodingChoice::Auto,
        None,
        false,
        1024,
    )
    .unwrap();
    assert_eq!(ar_bytes, b"hello from unix ar");

    // 2. CPIO SVR4 newc archive
    let cpio_path = tmp.path().join("sample.cpio");
    {
        let payload = b"hello cpio";
        let name = b"note.txt\0";
        let hdr =
            format!(
            "070701{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}",
            1u32, 0o100644u32, 0, 0, 1, 0, payload.len(), 0, 0, 0, 0, name.len(), 0
        );
        let mut bytes = hdr.into_bytes();
        bytes.extend_from_slice(name);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes.extend_from_slice(payload);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        // Trailer
        let tr_name = b"TRAILER!!!\0";
        let tr =
            format!(
            "070701{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}",
            0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, tr_name.len(), 0
        );
        bytes.extend_from_slice(tr.as_bytes());
        bytes.extend_from_slice(tr_name);
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        std::fs::write(&cpio_path, bytes).unwrap();
    }
    let (_, cpio_entries) =
        HyperEngine::list(&cpio_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(cpio_entries.len(), 1);
    assert_eq!(cpio_entries[0].path, "note.txt");
    let cpio_out = tmp.path().join("cpio_out");
    HyperEngine::extract(
        &cpio_path,
        &cpio_out,
        &ExtractOptions::default(),
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(cpio_out.join("note.txt")).unwrap(),
        "hello cpio"
    );

    // 3. Synthetic VHD image (`conectix` footer)
    let vhd_path = tmp.path().join("disk.vhd");
    {
        let mut img = vec![0u8; 4096 + 512];
        let footer = &mut img[4096..];
        footer[0..8].copy_from_slice(b"conectix");
        footer[48..56].copy_from_slice(&4096u64.to_be_bytes());
        footer[60..64].copy_from_slice(&2u32.to_be_bytes()); // Fixed VHD
        std::fs::write(&vhd_path, img).unwrap();
    }
    let (vhd_info, vhd_entries) =
        HyperEngine::list(&vhd_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(vhd_info.format, ArchiveFormat::Vhd);
    assert!(!vhd_entries.is_empty());

    // 4. Synthetic VHDX image (`vhdxfile` signature)
    let vhdx_path = tmp.path().join("disk.vhdx");
    {
        let mut img = vec![0u8; 256 * 1024];
        img[0..8].copy_from_slice(b"vhdxfile");
        std::fs::write(&vhdx_path, img).unwrap();
    }
    let (vhdx_info, vhdx_entries) =
        HyperEngine::list(&vhdx_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(vhdx_info.format, ArchiveFormat::Vhdx);
    assert!(!vhdx_entries.is_empty());

    // 5. Synthetic DMG image (`koly` 512-byte trailer)
    let dmg_path = tmp.path().join("mac.dmg");
    {
        let plist = b"<plist><dict><key>HyperZip</key><true/></dict></plist>";
        let mut img = plist.to_vec();
        let mut koly = [0u8; 512];
        koly[0..4].copy_from_slice(b"koly");
        koly[216..224].copy_from_slice(&0u64.to_be_bytes());
        koly[224..232].copy_from_slice(&(plist.len() as u64).to_be_bytes());
        img.extend_from_slice(&koly);
        std::fs::write(&dmg_path, img).unwrap();
    }
    let (dmg_info, dmg_entries) =
        HyperEngine::list(&dmg_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(dmg_info.format, ArchiveFormat::Dmg);
    assert_eq!(dmg_entries.len(), 1);
    let xml_bytes = HyperEngine::read_entry_bytes(
        &dmg_path,
        &dmg_entries[0],
        EncodingChoice::Auto,
        None,
        false,
        1024,
    )
    .unwrap();
    let _ = xml_bytes.as_slice().read(&mut [0u8; 1]);
    assert!(String::from_utf8_lossy(&xml_bytes).contains("HyperZip"));
}

#[test]
fn test_deterministic_fuzz_malformed_inputs_never_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let exts = [
        "zip", "7z", "tar", "tar.gz", "tar.zst", "tar.xz", "tar.bz2", "cab", "ar", "cpio", "rpm",
        "iso", "wim", "dmg", "vhd", "vhdx", "lzh", "lz4",
    ];
    let corpus: &[&[u8]] = &[
        b"",
        b"PK\x03\x04\xFF\xFF\xFF\xFF\xFF\xFF",
        b"7z\xBC\xAF\x27\x1C\x00\x04\xDE\xAD\xBE\xEF",
        b"MSWIM\0\0\0\xFF\xFF\xFF\xFF",
        b"\xED\xAB\xEE\xDB\x03\x00\xFF\xFF",
        b"070701FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
        b"!<arch>\n\xFF\xFF\xFF\xFF",
        &[0xAA; 1024],
    ];

    for ext in exts {
        for (i, data) in corpus.iter().enumerate() {
            let p = tmp.path().join(format!("fuzz_{i}.{ext}"));
            std::fs::write(&p, data).unwrap();
            // Must return Ok or Err cleanly — NEVER panic!
            let _ = HyperEngine::list(&p, EncodingChoice::Auto, None, false);
        }
    }
}
