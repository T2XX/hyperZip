use hyperzip_core::hash::{compute_file_hash, compute_file_hashes, HashAlgorithm};
use hyperzip_core::health::format_health_percent;
use hyperzip_core::sm2_sign::{
    generate_sm2_keypair, sign_file_sm2, sm2_sign_bytes, sm2_verify_bytes, verify_file_sm2,
};
use hyperzip_core::types::{CancelToken, CompressOptions, ExtractOptions};
use hyperzip_core::HyperEngine;
use std::fs;
use tempfile::tempdir;

#[test]
fn sm2_bytes_and_file_sign_verify_roundtrip() {
    let kp = generate_sm2_keypair(Some("hyperzip@test")).expect("keygen failed");
    let other_kp = generate_sm2_keypair(Some("hyperzip@test")).expect("second keygen failed");

    let sig = sm2_sign_bytes(b"hello guomi", &kp.secret_key_hex, Some(&kp.dist_id))
        .expect("sign bytes failed");
    assert!(
        sm2_verify_bytes(b"hello guomi", &sig, &kp.public_key_hex, Some(&kp.dist_id))
            .expect("verify bytes failed")
    );
    assert!(
        !sm2_verify_bytes(b"tampered", &sig, &kp.public_key_hex, Some(&kp.dist_id))
            .expect("verify tampered failed")
    );

    let dir = tempdir().unwrap();
    let file = dir.path().join("archive.bin");
    let sig_file = dir.path().join("archive.bin.sm2");
    fs::write(&file, b"HyperZip SM2/SM3 integrity payload").unwrap();

    sign_file_sm2(
        &file,
        &kp.secret_key_hex,
        Some(&kp.dist_id),
        Some(&sig_file),
        None,
    )
    .expect("sign file failed");

    let ok_report = verify_file_sm2(&file, &sig_file, Some(&kp.public_key_hex), None).unwrap();
    assert!(ok_report.ok, "expected valid SM2 verification");

    let wrong_pk_report =
        verify_file_sm2(&file, &sig_file, Some(&other_kp.public_key_hex), None).unwrap();
    assert!(!wrong_pk_report.ok, "expected mismatch on untrusted key");

    fs::write(&file, b"HyperZip SM2/SM3 TAMPERED payload").unwrap();
    let tampered_report =
        verify_file_sm2(&file, &sig_file, Some(&kp.public_key_hex), None).unwrap();
    assert!(!tampered_report.ok, "expected failure on modified file");
}

#[test]
fn single_algorithm_hash_matches_bundle() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("data.bin");
    let payload: Vec<u8> = (0..1024 * 300).map(|i| (i % 251) as u8).collect();
    fs::write(&file, &payload).unwrap();

    let bundle = compute_file_hashes(&file, None).unwrap();
    assert_eq!(
        compute_file_hash(&file, HashAlgorithm::Blake3, None).unwrap(),
        bundle.blake3
    );
    assert_eq!(
        compute_file_hash(&file, HashAlgorithm::Sha256, None).unwrap(),
        bundle.sha256
    );
    assert_eq!(
        compute_file_hash(&file, HashAlgorithm::Crc32, None).unwrap(),
        bundle.crc32
    );
    assert_eq!(
        compute_file_hash(&file, HashAlgorithm::Sm3, None).unwrap(),
        bundle.sm3
    );
}

#[test]
fn health_percent_precision_and_bounds() {
    assert_eq!(format_health_percent(100, 0), "100%");
    assert_eq!(format_health_percent(0, 0), "100%");
    assert_eq!(format_health_percent(100, 100), "0%");
    assert_eq!(format_health_percent(10_000, 1), "99.9%");
    assert_eq!(format_health_percent(10_000, 9_999), "0.1%");
    assert_eq!(format_health_percent(100, 5), "95%");
    assert_eq!(format_health_percent(200, 1), "99.5%");
}

#[test]
fn modify_zip_cancel_leaves_no_temp_file() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("hello.txt");
    let extra = dir.path().join("extra.txt");
    let arc = dir.path().join("sample.zip");
    fs::write(&src, b"hello world").unwrap();
    fs::write(&extra, b"extra content").unwrap();

    let opts = CompressOptions::default();
    let cancel = CancelToken::new();
    HyperEngine::compress(&arc, &[src], &opts, &cancel, None).unwrap();

    let cancelled = CancelToken::new();
    cancelled.cancel();
    let res = HyperEngine::modify(
        &arc,
        &[extra],
        &[],
        None,
        &opts,
        None,
        false,
        &cancelled,
        None,
    );
    assert!(res.is_err());

    let leftover: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains("tmp"))
        .collect();
    assert!(
        leftover.is_empty(),
        "expected no leftover temp files, found: {leftover:?}"
    );
}

#[test]
fn tar_lz4_roundtrip_and_smart_stem() {
    use hyperzip_core::formats::smart_archive_stem;
    use hyperzip_core::types::{ArchiveFormat, ExtractOptions};
    use std::path::Path;

    assert_eq!(smart_archive_stem(Path::new("backup.tar.br")), "backup");
    assert_eq!(smart_archive_stem(Path::new("backup.tar.lz4")), "backup");
    assert_eq!(smart_archive_stem(Path::new("backup.tar.zst")), "backup");
    assert_eq!(smart_archive_stem(Path::new("data.tar.br.001")), "data");
    assert_eq!(smart_archive_stem(Path::new("data.tar.lz4.001")), "data");

    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("pkg");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("a.txt"), b"alpha lz4 tar content").unwrap();
    fs::write(src_dir.join("b.bin"), vec![42u8; 4096]).unwrap();

    let arc = dir.path().join("bundle.tar.lz4");
    assert_eq!(ArchiveFormat::detect(&arc), Some(ArchiveFormat::TarLz4));

    let cancel = CancelToken::new();
    let comp_opts = CompressOptions::default();
    HyperEngine::compress(&arc, &[src_dir], &comp_opts, &cancel, None).unwrap();

    let (info, entries) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::TarLz4);
    assert!(entries.iter().any(|e| e.path.ends_with("a.txt")));
    assert!(entries.iter().any(|e| e.path.ends_with("b.bin")));

    let out_dir = dir.path().join("out");
    let ext_opts = ExtractOptions {
        smart_extract: false,
        ..Default::default()
    };
    HyperEngine::extract(&arc, &out_dir, &ext_opts, &cancel, None).unwrap();
    assert_eq!(
        fs::read(out_dir.join("pkg/a.txt")).unwrap(),
        b"alpha lz4 tar content"
    );
    assert_eq!(
        fs::read(out_dir.join("pkg/b.bin")).unwrap(),
        vec![42u8; 4096]
    );
}

#[test]
fn test_rename_and_replace_entry_in_zip_and_tar() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("hello.txt");
    fs::write(&src, b"original content").unwrap();
    let cancel = CancelToken::new();
    let opts = CompressOptions::default();

    for name in ["edit.zip", "edit.tar.zst"] {
        let arc = dir.path().join(name);
        HyperEngine::compress(&arc, std::slice::from_ref(&src), &opts, &cancel, None).unwrap();

        HyperEngine::rename_entry(
            &arc,
            "hello.txt",
            "docs/renamed.txt",
            &opts,
            None,
            false,
            &cancel,
            None,
        )
        .unwrap();

        let (_, entries) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
        assert!(entries.iter().any(|e| e.path == "docs/renamed.txt"));
        assert!(!entries.iter().any(|e| e.path == "hello.txt"));

        HyperEngine::replace_entry_bytes(
            &arc,
            "docs/renamed.txt",
            b"updated via preview editor",
            &opts,
            None,
            false,
            &cancel,
            None,
        )
        .unwrap();

        let (_, entries2) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
        let renamed = entries2
            .iter()
            .find(|e| e.path == "docs/renamed.txt")
            .unwrap();
        let bytes =
            HyperEngine::read_entry_bytes(&arc, renamed, Default::default(), None, false, 4096)
                .unwrap();
        assert_eq!(bytes, b"updated via preview editor");
    }
}

#[test]
fn test_batch_compress_each_extract_each_and_convert_batch() {
    use hyperzip_core::{ArchiveFormat, ExtractOptions};
    let dir = tempdir().unwrap();
    let d1 = dir.path().join("alpha");
    let d2 = dir.path().join("beta");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();
    fs::write(d1.join("a.txt"), b"from alpha").unwrap();
    fs::write(d2.join("b.txt"), b"from beta").unwrap();

    let out_arcs = dir.path().join("arcs");
    let cancel = CancelToken::new();
    let opts = CompressOptions::default();
    let reps = HyperEngine::compress_each(
        &[d1, d2],
        Some(&out_arcs),
        ArchiveFormat::Zip,
        &opts,
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(reps.len(), 2);
    assert!(out_arcs.join("alpha.zip").exists());
    assert!(out_arcs.join("beta.zip").exists());

    let out_ext = dir.path().join("ext");
    let ex_reps = HyperEngine::extract_each(
        &[out_arcs.join("alpha.zip"), out_arcs.join("beta.zip")],
        Some(&out_ext),
        &ExtractOptions::default(),
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(ex_reps.len(), 2);
    assert_eq!(
        fs::read(out_ext.join("alpha/alpha/a.txt")).unwrap(),
        b"from alpha"
    );
    assert_eq!(
        fs::read(out_ext.join("beta/beta/b.txt")).unwrap(),
        b"from beta"
    );

    let out_conv = dir.path().join("conv");
    let conv_reps = HyperEngine::convert_batch(
        &[out_arcs.join("alpha.zip"), out_arcs.join("beta.zip")],
        Some(&out_conv),
        ArchiveFormat::TarZst,
        &ExtractOptions::default(),
        &opts,
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(conv_reps.len(), 2);
    assert!(out_conv.join("alpha.tar.zst").exists());
    assert!(out_conv.join("beta.tar.zst").exists());
}

#[test]
fn test_templates_and_gitignore_exclude() {
    use hyperzip_core::config::{CompressTemplate, HyperConfig};
    use hyperzip_core::ArchiveFormat;

    let mut cfg = HyperConfig::default();
    let tpl = CompressTemplate {
        name: "rust-src".to_string(),
        format: ArchiveFormat::SevenZ,
        preset: hyperzip_core::CompressionPreset::Ultra,
        codec: hyperzip_core::CodecChoice::Auto,
        level: Some(7),
        split_volume_size: None,
        smart_store: true,
        solid_type_cluster: true,
        encrypt_headers: false,
        privacy_mode: true,
        exclude_patterns: vec!["target/".to_string()],
        respect_gitignore: true,
    };
    cfg.upsert_template(tpl);
    assert!(cfg.find_template("RUST-SRC").is_some());
    let mut opts = CompressOptions::default();
    cfg.find_template("rust-src")
        .unwrap()
        .apply_to_options(&mut opts);
    assert!(opts.respect_gitignore);
    assert!(opts.privacy_mode);
    assert_eq!(opts.exclude_patterns, vec!["target/".to_string()]);
    assert!(cfg.remove_template("rust-src"));
    assert!(cfg.find_template("rust-src").is_none());

    let dir = tempdir().unwrap();
    let proj = dir.path().join("proj");
    fs::create_dir_all(proj.join("ignored_dir")).unwrap();
    fs::write(proj.join(".gitignore"), "# comment\n*.log\nignored_dir/\n").unwrap();
    fs::write(proj.join("keep.rs"), b"fn main() {}").unwrap();
    fs::write(proj.join("skip.log"), b"noise").unwrap();
    fs::write(proj.join("ignored_dir/secret.txt"), b"skip me").unwrap();

    let arc = dir.path().join("proj.zip");
    let cancel = CancelToken::new();
    let comp_opts = CompressOptions {
        respect_gitignore: true,
        ..Default::default()
    };
    HyperEngine::compress(&arc, &[proj], &comp_opts, &cancel, None).unwrap();
    let (_, entries) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
    assert!(entries.iter().any(|e| e.path.ends_with("keep.rs")));
    assert!(!entries.iter().any(|e| e.path.ends_with("skip.log")));
    assert!(!entries.iter().any(|e| e.path.ends_with("secret.txt")));
}

#[test]
fn corrupted_vault_refuses_silent_overwrite() {
    let dir = tempdir().unwrap();
    let vault_path = dir.path().join("vault.dpapi.json");
    let raw_corrupt = "{ broken json";
    fs::write(&vault_path, raw_corrupt).unwrap();

    let err = hyperzip_core::PasswordVault::open_at(vault_path.clone())
        .err()
        .expect("corrupted vault must return error");
    assert!(err.to_string().contains("corrupted"));
    assert_eq!(fs::read_to_string(&vault_path).unwrap(), raw_corrupt);
}

#[test]
fn vault_stores_sm2_key_separately_from_passwords() {
    let dir = tempdir().unwrap();
    let vault_path = dir.path().join("vault.dpapi.json");
    let mut vault = hyperzip_core::PasswordVault::open_at(vault_path).unwrap();

    let kp = generate_sm2_keypair(Some("vault@test")).unwrap();
    let id = vault
        .add_sm2_key(
            "signing-key",
            &kp.dist_id,
            &kp.public_key_hex,
            &kp.secret_key_hex,
        )
        .unwrap();

    // Must not appear in archive unlock candidate passwords.
    assert!(vault.candidate_passwords().is_empty());

    let list = vault.list_sm2_keys();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].label, "signing-key");
    assert_eq!(list[0].public_key_hex, kp.public_key_hex);

    let recovered = vault.get_sm2_secret_key(id).unwrap().unwrap();
    assert_eq!(recovered.as_str(), kp.secret_key_hex.as_str());

    assert!(vault.remove_sm2_key(id).unwrap());
    assert!(vault.list_sm2_keys().is_empty());
}

#[test]
fn sm2_der_signature_roundtrip_and_raw_file_verify() {
    use hyperzip_core::sm2_sign::{
        der_to_signature_hex, sign_file_sm2_der, signature_hex_to_der, verify_file_sm2_der,
    };

    let kp = generate_sm2_keypair(Some("der@test")).unwrap();
    let sig_hex = sm2_sign_bytes(b"der test", &kp.secret_key_hex, Some(&kp.dist_id)).unwrap();
    let der = signature_hex_to_der(&sig_hex).unwrap();
    assert_eq!(der[0], 0x30);
    let back_hex = der_to_signature_hex(&der).unwrap();
    assert_eq!(back_hex.to_ascii_lowercase(), sig_hex.to_ascii_lowercase());

    let dir = tempdir().unwrap();
    let file = dir.path().join("payload.bin");
    let sig_der = dir.path().join("payload.bin.sig");
    fs::write(&file, b"standard raw SM2-SM3 DER payload").unwrap();

    sign_file_sm2_der(&file, &kp.secret_key_hex, Some(&kp.dist_id), Some(&sig_der)).unwrap();
    assert!(verify_file_sm2_der(&file, &sig_der, &kp.public_key_hex, Some(&kp.dist_id)).unwrap());

    fs::write(&file, b"tampered payload").unwrap();
    assert!(!verify_file_sm2_der(&file, &sig_der, &kp.public_key_hex, Some(&kp.dist_id)).unwrap());
}

#[test]
fn malformed_cyclic_iso_directory_terminates_cleanly() {
    // Build a tiny 20-sector ISO 9660 image whose root directory (LBA 18)
    // points to LBA 19, and LBA 19 points back to LBA 18 (cycle), plus a
    // bogus huge extent length past EOF.
    let mut img = vec![0u8; 20 * 2048];
    // Sector 16: Primary Volume Descriptor
    let pvd = &mut img[16 * 2048..17 * 2048];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[158..162].copy_from_slice(&18u32.to_le_bytes()); // root LBA
    pvd[166..170].copy_from_slice(&2048u32.to_le_bytes()); // root len
                                                           // Sector 17: Volume Descriptor Set Terminator
    let term = &mut img[17 * 2048..18 * 2048];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");

    // Helper to write a minimal directory record pointing to `target_lba`
    let write_dir_rec = |buf: &mut [u8], target_lba: u32, size: u32, name: &[u8]| {
        let rec_len = 33 + name.len();
        buf[0] = rec_len as u8;
        buf[2..6].copy_from_slice(&target_lba.to_le_bytes());
        buf[10..14].copy_from_slice(&size.to_le_bytes());
        buf[25] = 0x02; // directory
        buf[32] = name.len() as u8;
        buf[33..33 + name.len()].copy_from_slice(name);
    };

    write_dir_rec(&mut img[18 * 2048..], 19, 2048, b"LOOP_A");
    write_dir_rec(&mut img[19 * 2048..], 18, 32 * 1024 * 1024, b"LOOP_B");

    let dir = tempdir().unwrap();
    let iso_path = dir.path().join("cyclic.iso");
    fs::write(&iso_path, &img).unwrap();

    let (_, entries) = HyperEngine::list(&iso_path, Default::default(), None, false).unwrap();
    assert!(!entries.is_empty());
}

#[test]
fn zip_comment_inplace_preserves_entries_and_updates_list() {
    use hyperzip_core::types::ArchiveFormat;
    let dir = tempdir().unwrap();
    let src = dir.path().join("data.txt");
    fs::write(&src, b"payload-data").unwrap();
    let arc = dir.path().join("c.zip");
    let cancel = CancelToken::new();
    HyperEngine::compress(
        &arc,
        std::slice::from_ref(&src),
        &CompressOptions::default(),
        &cancel,
        None,
    )
    .unwrap();
    let size_before = fs::metadata(&arc).unwrap().len();

    // Set comment -> O(1) in-place patch (file length only grows by comment length).
    HyperEngine::set_archive_comment(&arc, Some("hello 世界")).unwrap();
    let size_after = fs::metadata(&arc).unwrap().len();
    assert_eq!(
        size_after,
        size_before + "hello 世界".len() as u64,
        "comment must be patched at EOF without rebuilding entries"
    );
    let (info, _) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Zip);
    assert_eq!(info.comment.as_deref(), Some("hello 世界"));

    // Shorten & clear comment.
    HyperEngine::set_archive_comment(&arc, Some("x")).unwrap();
    let (info2, _) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
    assert_eq!(info2.comment.as_deref(), Some("x"));
    assert_eq!(fs::metadata(&arc).unwrap().len(), size_before + 1);

    HyperEngine::set_archive_comment(&arc, None).unwrap();
    let (info3, _) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
    assert_eq!(info3.comment, None);
    assert_eq!(fs::metadata(&arc).unwrap().len(), size_before);
}

#[test]
fn zip_rename_and_move_entries_zero_recompress_and_encrypted_preserved() {
    let dir = tempdir().unwrap();
    let d = dir.path().join("src");
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("a.txt"), b"hello-a").unwrap();
    fs::write(d.join("sub/b.txt"), b"hello-b").unwrap();
    fs::write(d.join("c.txt"), b"hello-c").unwrap();

    let arc = dir.path().join("enc.zip");
    let cancel = CancelToken::new();
    let opts = CompressOptions {
        password: Some("topsecret".to_string()),
        ..Default::default()
    };
    HyperEngine::compress(&arc, &[d], &opts, &cancel, None).unwrap();
    // Find top folder prefix inside archive
    let (_, entries) =
        HyperEngine::list(&arc, Default::default(), Some("topsecret"), false).unwrap();
    let a_path = entries
        .iter()
        .find(|e| e.path.ends_with("src/a.txt"))
        .unwrap()
        .path
        .clone();
    let sub_dir = a_path.trim_end_matches("a.txt").to_string() + "sub";

    // Rename an AES-encrypted entry WITHOUT supplying password -> raw copy still works!
    let new_a = a_path.replace("a.txt", "renamed_a.txt");
    HyperEngine::rename_entry(&arc, &a_path, &new_a, &opts, None, false, &cancel, None).unwrap();

    // Batch move two entries into moved_target/ in a single pass (without password too).
    HyperEngine::move_entries(
        &arc,
        &[new_a.clone(), format!("{sub_dir}/b.txt")],
        "moved_target",
        &opts,
        None,
        false,
        &cancel,
        None,
    )
    .unwrap();

    let (_, after) = HyperEngine::list(&arc, Default::default(), Some("topsecret"), false).unwrap();
    assert!(after
        .iter()
        .any(|e| e.path == "moved_target/renamed_a.txt" && e.encrypted));
    assert!(after
        .iter()
        .any(|e| e.path == "moved_target/b.txt" && e.encrypted));
    assert!(after.iter().any(|e| e.path.ends_with("c.txt")));
    assert!(!after.iter().any(|e| e.path == a_path));

    // Extract with password to verify raw-copied encrypted payloads decrypt cleanly.
    let out = dir.path().join("out");
    HyperEngine::extract(
        &arc,
        &out,
        &ExtractOptions {
            password: Some("topsecret".to_string()),
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(
        fs::read(out.join("moved_target/renamed_a.txt")).unwrap(),
        b"hello-a"
    );
    assert_eq!(
        fs::read(out.join("moved_target/b.txt")).unwrap(),
        b"hello-b"
    );

    // Untouched encrypted entry also remained valid (AES extra preserved).
    let c_entry = after.iter().find(|e| e.path.ends_with("c.txt")).unwrap();
    let c_bytes = HyperEngine::read_entry_bytes(
        &arc,
        c_entry,
        Default::default(),
        Some("topsecret"),
        false,
        1024,
    )
    .unwrap();
    assert_eq!(c_bytes, b"hello-c");

    // Renaming onto an existing target path must fail and leave archive unchanged.
    let err = HyperEngine::rename_entry(
        &arc,
        "moved_target/b.txt",
        "moved_target/renamed_a.txt",
        &opts,
        Some("topsecret"),
        false,
        &cancel,
        None,
    );
    assert!(err.is_err());
    let (_, still) = HyperEngine::list(&arc, Default::default(), None, false).unwrap();
    assert!(still.iter().any(|e| e.path == "moved_target/b.txt"));
}

#[test]
fn batch_concurrent_extract_and_convert_isolates_failures_and_password_modes() {
    use hyperzip_core::{ArchiveFormat, ConvertPasswordMode};
    let dir = tempdir().unwrap();
    let cancel = CancelToken::new();

    // Build two source zips and one broken zip.
    let mut src_arcs = Vec::new();
    for name in ["one", "two"] {
        let fdir = dir.path().join(format!("{name}_files"));
        fs::create_dir_all(fdir.join("inner")).unwrap();
        fs::write(fdir.join("inner/file.txt"), format!("content-{name}")).unwrap();
        let arc = dir.path().join(format!("{name}.zip"));
        HyperEngine::compress(
            &arc,
            std::slice::from_ref(&fdir),
            &CompressOptions::default(),
            &cancel,
            None,
        )
        .unwrap();
        src_arcs.push(arc);
    }
    let bad = dir.path().join("broken.zip");
    fs::write(&bad, b"not a real zip").unwrap();
    let mut inputs = src_arcs.clone();
    inputs.push(bad.clone());

    // Concurrent batch extract: bad archive fails, good ones succeed into independent dirs.
    let ex_base = dir.path().join("ex_all");
    let ex_rep = HyperEngine::extract_each_concurrent(
        &inputs,
        Some(&ex_base),
        &ExtractOptions::default(),
        3,
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(ex_rep.succeeded(), 2);
    assert_eq!(ex_rep.failed(), 1);
    assert!(ex_base.join("one/one_files/inner/file.txt").exists());
    assert!(ex_base.join("two/two_files/inner/file.txt").exists());

    // Concurrent batch convert -> .7z with fixed password; broken zip isolated.
    let conv_dir = dir.path().join("conv7z");
    let cv = HyperEngine::convert_batch_concurrent(
        &inputs,
        Some(&conv_dir),
        ArchiveFormat::SevenZ,
        &ExtractOptions::default(),
        &CompressOptions {
            password: Some("inherited".to_string()),
            ..Default::default()
        },
        &ConvertPasswordMode::Fixed("inherited".to_string()),
        2,
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(cv.succeeded(), 2, "failures: {:?}", cv.failures);
    assert_eq!(cv.failed(), 1);
    assert!(conv_dir.join("one.7z").exists());
    assert!(conv_dir.join("two.7z").exists());

    // Convert .7z -> .tar.zst keeping directory structure (tar has no encryption; mode ignored).
    let cv2 = HyperEngine::convert_batch_concurrent(
        &[conv_dir.join("one.7z")],
        Some(&dir.path().join("conv_tz")),
        ArchiveFormat::TarZst,
        &ExtractOptions {
            password: Some("inherited".to_string()),
            ..Default::default()
        },
        &CompressOptions::default(),
        &ConvertPasswordMode::KeepSource,
        1,
        &cancel,
        None,
    )
    .unwrap();
    assert_eq!(cv2.succeeded(), 1, "failures: {:?}", cv2.failures);
    let tz_out = dir.path().join("tz_out");
    HyperEngine::extract(
        &dir.path().join("conv_tz/one.tar.zst"),
        &tz_out,
        &ExtractOptions::default(),
        &cancel,
        None,
    )
    .unwrap();
    assert!(tz_out.join("one_files/inner/file.txt").exists());
    assert_eq!(
        fs::read_to_string(tz_out.join("one_files/inner/file.txt")).unwrap(),
        "content-one"
    );
}

#[test]
fn batch_move_entries_single_pass_in_7z_and_tar_zst() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("pack");
    fs::create_dir_all(src.join("docs")).unwrap();
    fs::create_dir_all(src.join("img")).unwrap();
    fs::write(src.join("docs/a.txt"), b"doc-a").unwrap();
    fs::write(src.join("docs/b.txt"), b"doc-b").unwrap();
    fs::write(src.join("img/c.bin"), b"img-c").unwrap();
    let cancel = CancelToken::new();

    for ext in ["7z", "tar.zst"] {
        let arc = dir.path().join(format!("multi.{ext}"));
        HyperEngine::compress(
            &arc,
            std::slice::from_ref(&src),
            &CompressOptions::default(),
            &cancel,
            None,
        )
        .unwrap();
        HyperEngine::move_entries(
            &arc,
            &["pack/docs".to_string(), "pack/img/c.bin".to_string()],
            "archive_root/merged",
            &CompressOptions::default(),
            None,
            false,
            &cancel,
            None,
        )
        .unwrap();

        let out = dir.path().join(format!("out_{ext}"));
        HyperEngine::extract(&arc, &out, &ExtractOptions::default(), &cancel, None).unwrap();
        assert_eq!(
            fs::read_to_string(out.join("archive_root/merged/docs/a.txt")).unwrap(),
            "doc-a"
        );
        assert_eq!(
            fs::read_to_string(out.join("archive_root/merged/docs/b.txt")).unwrap(),
            "doc-b"
        );
        assert_eq!(
            fs::read_to_string(out.join("archive_root/merged/c.bin")).unwrap(),
            "img-c"
        );
        assert!(!out.join("pack/docs").exists());
    }

    // Plain unencrypted ZIP (real CRC32 in CD) rename/move roundtrip via 7-Zip-style CRC check.
    let udir = dir.path().join("plain_src");
    fs::create_dir_all(udir.join("old_dir")).unwrap();
    fs::write(udir.join("old_dir/plain.txt"), b"plain payload").unwrap();
    fs::write(udir.join("keep.txt"), b"keep payload").unwrap();
    let uz = dir.path().join("plain.zip");
    HyperEngine::compress(
        &uz,
        std::slice::from_ref(&udir),
        &CompressOptions::default(),
        &cancel,
        None,
    )
    .unwrap();
    HyperEngine::rename_entries(
        &uz,
        &[
            (
                "plain_src/old_dir/plain.txt".to_string(),
                "dst_dir/renamed.txt".to_string(),
            ),
            (
                "plain_src/keep.txt".to_string(),
                "dst_dir/keep.txt".to_string(),
            ),
        ],
        &CompressOptions::default(),
        None,
        false,
        &cancel,
        None,
    )
    .unwrap();
    let uout = dir.path().join("plain_out");
    HyperEngine::extract(&uz, &uout, &ExtractOptions::default(), &cancel, None).unwrap();
    assert_eq!(
        fs::read_to_string(uout.join("dst_dir/renamed.txt")).unwrap(),
        "plain payload"
    );
    assert_eq!(
        fs::read_to_string(uout.join("dst_dir/keep.txt")).unwrap(),
        "keep payload"
    );
}
