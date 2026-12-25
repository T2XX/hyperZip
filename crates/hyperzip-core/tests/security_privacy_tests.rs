//! Tests for Inbound Protection (MotW, RTLO, double ext, scripts),
//! Outbound Privacy (clean mode, source deletion), and Password Strength & CSPRNG.

use hyperzip_core::security::{
    contains_bidi_override, format_safe_display_name, inspect_entry_risk, is_os_junk_file,
    sanitize_archive_path, FileRiskKind, RiskLevel, SecurityPolicy,
};
use hyperzip_core::{
    evaluate_password_strength, generate_strong_password, CancelToken, CompressOptions,
    ExtractOptions, HyperEngine, PasswordGenOptions, PasswordStrength,
};
use std::path::PathBuf;

#[test]
fn test_rtlo_and_dangerous_filename_detection() {
    let rtlo = "发票\u{202E}gpj.exe";
    assert!(contains_bidi_override(rtlo));
    let report = inspect_entry_risk(rtlo);
    assert_eq!(report.level, RiskLevel::Critical);
    assert!(report.reasons.contains(&FileRiskKind::RtloSpoofing));
    assert!(report.safe_display_name.contains("[U+202E]"));
    assert!(!format_safe_display_name(rtlo).contains('\u{202E}'));

    let dbl = inspect_entry_risk("docs/salary.pdf.exe");
    assert_eq!(dbl.level, RiskLevel::Critical);
    assert!(dbl.reasons.contains(&FileRiskKind::DoubleExtension));
    assert!(dbl.reasons.contains(&FileRiskKind::Executable));

    let lnk = inspect_entry_risk("open_me.lnk");
    assert_eq!(lnk.level, RiskLevel::Critical);
    assert!(lnk.reasons.contains(&FileRiskKind::Shortcut));

    let ps1 = inspect_entry_risk("setup.ps1");
    assert_eq!(ps1.level, RiskLevel::Warning);
    assert!(ps1.reasons.contains(&FileRiskKind::Script));

    let vbs = inspect_entry_risk("macro.vbs");
    assert_eq!(vbs.level, RiskLevel::Warning);
    assert!(vbs.reasons.contains(&FileRiskKind::Script));

    let safe = inspect_entry_risk("photos/vacation.jpg");
    assert_eq!(safe.level, RiskLevel::Safe);
    assert!(!safe.is_risky());
}

#[test]
fn test_block_rtlo_in_sanitize_archive_path() {
    // `block_rtlo_names` now defaults to `true` — no opt-in required.
    let policy = SecurityPolicy::default();
    assert!(
        policy.block_rtlo_names,
        "RTLO hard block should be on by default"
    );
    let dest = PathBuf::from("out");
    let res = sanitize_archive_path("evil\u{202E}txt.exe", &dest, &policy);
    assert!(
        res.is_err(),
        "RTLO entry must be blocked under default policy"
    );

    // Opt-out still works for the rare legitimate case.
    let relaxed = SecurityPolicy {
        block_rtlo_names: false,
        ..Default::default()
    };
    let res2 = sanitize_archive_path("evil\u{202E}txt.exe", &dest, &relaxed);
    assert!(res2.is_ok(), "opt-out should permit RTLO through");
}

#[test]
fn test_os_junk_filter_and_privacy_mode_zip() {
    assert!(is_os_junk_file(".DS_Store"));
    assert!(is_os_junk_file("sub/Thumbs.db"));
    assert!(is_os_junk_file("sub/desktop.ini"));
    assert!(is_os_junk_file("__MACOSX/._file.txt"));
    assert!(is_os_junk_file("._secret"));
    assert!(!is_os_junk_file("docs/report.pdf"));

    let tmp = tempfile::tempdir().unwrap();
    let src_dir = tmp.path().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(src_dir.join("real.txt"), b"hello privacy").unwrap();
    std::fs::write(src_dir.join(".DS_Store"), b"junk").unwrap();
    std::fs::write(src_dir.join("Thumbs.db"), b"junk").unwrap();
    std::fs::write(src_dir.join("desktop.ini"), b"junk").unwrap();

    let out_zip = tmp.path().join("clean.zip");
    let opts = CompressOptions {
        privacy_mode: true,
        ..Default::default()
    };
    let cancel = CancelToken::new();
    let report = HyperEngine::compress(&out_zip, &[src_dir], &opts, &cancel, None).unwrap();
    assert!(report.archive_bytes > 0);

    let (_, entries) =
        HyperEngine::list(&out_zip, hyperzip_core::EncodingChoice::Auto, None, false).unwrap();
    let names: Vec<String> = entries.into_iter().map(|e| e.path).collect();
    assert!(names.iter().any(|n| n.ends_with("real.txt")));
    assert!(!names.iter().any(|n| n.contains(".DS_Store")));
    assert!(!names.iter().any(|n| n.contains("Thumbs.db")));
    assert!(!names.iter().any(|n| n.contains("desktop.ini")));
}

#[test]
fn test_delete_sources_after_compress() {
    let tmp = tempfile::tempdir().unwrap();
    let secret = tmp.path().join("secret.txt");
    std::fs::write(&secret, b"top secret data to delete after archiving").unwrap();

    let out_zip = tmp.path().join("encrypted.zip");
    let opts = CompressOptions {
        password: Some("Str0ng!Pass#2026!XYZ".to_string()),
        delete_sources_after_compress: true,
        ..Default::default()
    };
    let cancel = CancelToken::new();
    HyperEngine::compress(
        &out_zip,
        std::slice::from_ref(&secret),
        &opts,
        &cancel,
        None,
    )
    .unwrap();

    assert!(out_zip.exists());
    assert!(!secret.exists(), "source file should have been removed");
}

#[cfg(windows)]
#[test]
fn test_motw_zone_identifier_inheritance_on_extract() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("hello.txt");
    std::fs::write(&input, b"motw test payload").unwrap();

    let archive = tmp.path().join("downloaded.zip");
    let cancel = CancelToken::new();
    HyperEngine::compress(
        &archive,
        &[input],
        &CompressOptions::default(),
        &cancel,
        None,
    )
    .unwrap();

    // Attach Zone.Identifier=3 (Internet Zone) to the archive
    let zone = hyperzip_win::motw::ZoneIdentifier::internet_zone();
    let wrote = hyperzip_win::motw::write_zone_identifier(&archive, &zone).unwrap();
    if !wrote {
        // Non-NTFS temp filesystem; skip gracefully
        return;
    }

    let extract_dir = tmp.path().join("extracted");
    let ext_opts = ExtractOptions::default();
    assert!(ext_opts.security.propagate_motw);
    let rep = HyperEngine::extract(&archive, &extract_dir, &ext_opts, &cancel, None).unwrap();
    assert_eq!(rep.extracted_files, 1);

    let extracted_file = extract_dir.join("hello.txt");
    assert!(extracted_file.exists());
    let inherited = hyperzip_win::motw::read_zone_identifier(&extracted_file)
        .unwrap()
        .expect("MotW Zone.Identifier must be inherited by extracted file");
    assert_eq!(inherited.zone_id(), Some(3));
}

#[test]
fn test_password_strength_and_generator() {
    let weak = evaluate_password_strength("123456");
    assert!(weak.is_common_weak);
    assert_eq!(weak.level, PasswordStrength::VeryWeak);
    assert!(!weak.warnings.is_empty());

    let empty = evaluate_password_strength("");
    assert_eq!(empty.score, 0);

    let gen_opts = PasswordGenOptions {
        length: 24,
        ..Default::default()
    };
    let generated = generate_strong_password(&gen_opts);
    assert_eq!(generated.chars().count(), 24);
    let report = evaluate_password_strength(&generated);
    assert!(
        matches!(
            report.level,
            PasswordStrength::Strong | PasswordStrength::VeryStrong
        ),
        "generated password should be strong, got {:?}",
        report
    );
    assert!(!report.is_common_weak);
}
