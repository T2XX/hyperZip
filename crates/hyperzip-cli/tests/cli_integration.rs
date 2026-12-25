use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn hzip_bin() -> &'static str {
    env!("CARGO_BIN_EXE_hzip")
}

fn hzip() -> Command {
    Command::new(hzip_bin())
}

#[test]
fn cli_info_json_succeeds() {
    let out = Command::new(hzip_bin())
        .args(["--json", "info"])
        .output()
        .expect("failed to execute hzip");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("info --json must emit valid JSON");
    assert!(val.is_object(), "expected JSON object from hzip info");
}

#[test]
fn cli_compress_list_test_extract_tar_lz4_and_zip() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("hello.txt"), b"hello from cli test").unwrap();

    for ext in ["zip", "tar.lz4"] {
        let arc = dir.path().join(format!("sample.{ext}"));
        let extract_dir = dir.path().join(format!("out_{ext}"));

        let comp = Command::new(hzip_bin())
            .args(["--json", "a", arc.to_str().unwrap(), src.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            comp.status.success(),
            "compress {ext} failed: {}",
            String::from_utf8_lossy(&comp.stderr)
        );
        // Every non-empty stdout line in --json mode must be valid JSON.
        let stdout = String::from_utf8_lossy(&comp.stdout);
        for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
            let _: serde_json::Value =
                serde_json::from_str(line).expect("NDJSON line must be valid JSON");
        }

        let list = Command::new(hzip_bin())
            .args(["--json", "l", arc.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(list.status.success());
        assert!(String::from_utf8_lossy(&list.stdout).contains("hello.txt"));

        let test = Command::new(hzip_bin())
            .args(["t", arc.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(test.status.success());

        let ext_out = Command::new(hzip_bin())
            .args([
                "x",
                arc.to_str().unwrap(),
                "-o",
                extract_dir.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            ext_out.status.success(),
            "extract {ext} failed: {}",
            String::from_utf8_lossy(&ext_out.stderr)
        );
        assert_eq!(
            fs::read(extract_dir.join("src/hello.txt")).unwrap(),
            b"hello from cli test"
        );
    }
}

#[test]
fn cli_sm2_sign_safe_key_inputs_and_verify() {
    let dir = tempdir().unwrap();
    let payload = dir.path().join("payload.bin");
    fs::write(&payload, b"hyperzip sm2 cli integration").unwrap();

    // 1. Keygen
    let kg = Command::new(hzip_bin())
        .args(["--json", "sm2", "keygen"])
        .output()
        .unwrap();
    assert!(
        kg.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&kg.stderr)
    );
    let kp: serde_json::Value = serde_json::from_slice(&kg.stdout).unwrap();
    let sk = kp["secret_key_hex"].as_str().unwrap();
    let pk = kp["public_key_hex"].as_str().unwrap();

    // 2. Sign with --key-file
    let key_file = dir.path().join("sk.hex");
    fs::write(&key_file, sk).unwrap();
    let sig_file = dir.path().join("kf.sm2");
    let s1 = Command::new(hzip_bin())
        .args([
            "sm2",
            "sign",
            payload.to_str().unwrap(),
            "--key-file",
            key_file.to_str().unwrap(),
            "-o",
            sig_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        s1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&s1.stderr)
    );

    // 3. Sign with HYPERZIP_SM2_SECRET_KEY env var
    let sig_env = dir.path().join("env.sm2");
    let s2 = Command::new(hzip_bin())
        .env("HYPERZIP_SM2_SECRET_KEY", sk)
        .args([
            "sm2",
            "sign",
            payload.to_str().unwrap(),
            "-o",
            sig_env.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        s2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&s2.stderr)
    );

    // 4. Sign with --secret-key-stdin
    let sig_stdin = dir.path().join("stdin.sm2");
    let mut child = Command::new(hzip_bin())
        .args([
            "sm2",
            "sign",
            payload.to_str().unwrap(),
            "--secret-key-stdin",
            "-o",
            sig_stdin.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(sk.as_bytes())
        .unwrap();
    let s3 = child.wait_with_output().unwrap();
    assert!(
        s3.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&s3.stderr)
    );

    // 5. Verify all three pass
    for sig in [&sig_file, &sig_env, &sig_stdin] {
        let v = Command::new(hzip_bin())
            .args([
                "sm2",
                "verify",
                payload.to_str().unwrap(),
                "--sig",
                sig.to_str().unwrap(),
                "--public-key",
                pk,
            ])
            .output()
            .unwrap();
        assert!(v.status.success(), "verify failed for {}", sig.display());
    }

    // 6. Tampered payload fails verification
    fs::write(&payload, b"TAMPERED").unwrap();
    let bad = Command::new(hzip_bin())
        .args([
            "sm2",
            "verify",
            payload.to_str().unwrap(),
            "--sig",
            sig_file.to_str().unwrap(),
            "--public-key",
            pk,
        ])
        .output()
        .unwrap();
    assert!(
        !bad.status.success(),
        "tampered payload must fail SM2 verify"
    );
}

#[test]
fn cli_hash_json_includes_sm3() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("hashme.txt");
    fs::write(&file, b"hash check").unwrap();

    let out = Command::new(hzip_bin())
        .args(["--json", "hash", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let arr = val.as_array().expect("expected JSON array from hzip hash");
    assert_eq!(arr.len(), 1);
    assert!(arr[0]["blake3"].is_string());
    assert!(arr[0]["sha256"].is_string());
    assert!(arr[0]["sm3"].is_string());
    assert!(arr[0]["crc32"].is_string());
}

#[test]
fn cli_comment_view_set_clear_and_rename_move() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("doc.txt");
    fs::write(&src, b"hello world").unwrap();
    let arc = dir.path().join("note.zip");

    let out = hzip()
        .args(["a", arc.to_str().unwrap(), src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = hzip()
        .args(["comment", arc.to_str().unwrap(), "中文注释 hello"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = hzip()
        .args(["comment", arc.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("中文注释 hello"));

    // Rename entry in place (no password needed).
    let out = hzip()
        .args(["rn", arc.to_str().unwrap(), "doc.txt", "renamed.txt"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Verify comment survived entry rename (raw-copy preserves EOCD comment).
    let out = hzip()
        .args(["--json", "comment", arc.to_str().unwrap()])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["comment"], "中文注释 hello");

    // Extract renamed entry and verify bytes.
    let dest = dir.path().join("out");
    let out = hzip()
        .args(["x", arc.to_str().unwrap(), "-o", dest.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(dest.join("renamed.txt")).unwrap(), b"hello world");

    // Clear comment.
    let out = hzip()
        .args(["comment", arc.to_str().unwrap(), "--clear"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = hzip()
        .args(["--json", "comment", arc.to_str().unwrap()])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["comment"].is_null());
}

#[test]
fn cli_batch_convert_password_modes_and_concurrent_extract_isolation() {
    let dir = tempdir().unwrap();
    let mut arcs = Vec::new();
    for name in ["alpha", "beta"] {
        let d = dir.path().join(format!("{name}_dir"));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("inner.txt"), format!("data-{name}")).unwrap();
        let arc = dir.path().join(format!("{name}.zip"));
        let out = hzip()
            .args([
                "a",
                arc.to_str().unwrap(),
                d.to_str().unwrap(),
                "-p",
                "pw123",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        arcs.push(arc);
    }
    let bad = dir.path().join("corrupt.zip");
    fs::write(&bad, b"broken bytes").unwrap();

    // Batch convert with --keep-password to .7z -> all outputs encrypted with source password.
    let conv_dir = dir.path().join("conv");
    let mut cmd = hzip();
    cmd.arg("batch-convert")
        .arg(&arcs[0])
        .arg(&arcs[1])
        .arg("--to")
        .arg("7z")
        .arg("--keep-password")
        .arg("-p")
        .arg("pw123")
        .arg("--jobs")
        .arg("2")
        .arg("-o")
        .arg(&conv_dir);
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(conv_dir.join("alpha.7z").exists());
    assert!(conv_dir.join("beta.7z").exists());

    // Wrong password on encrypted converted 7z must fail -> proves password was preserved.
    let t_wrong = hzip()
        .args([
            "t",
            conv_dir.join("alpha.7z").to_str().unwrap(),
            "-p",
            "wrong_pw",
        ])
        .output()
        .unwrap();
    assert!(!t_wrong.status.success());
    let t_ok = hzip()
        .args([
            "t",
            conv_dir.join("alpha.7z").to_str().unwrap(),
            "-p",
            "pw123",
        ])
        .output()
        .unwrap();
    assert!(
        t_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&t_ok.stderr)
    );

    // --keep-password with tar.zst should be rejected explicitly.
    let t_bad_mode = hzip()
        .args([
            "batch-convert",
            arcs[0].to_str().unwrap(),
            "--to",
            "tar.zst",
            "--keep-password",
        ])
        .output()
        .unwrap();
    assert!(!t_bad_mode.status.success());

    // Concurrent batch-extract with one corrupt archive: good ones extract to independent dirs,
    // command exits non-zero to signal partial failure.
    let ex_base = dir.path().join("ex_base");
    let mut cmd = hzip();
    cmd.arg("batch-extract")
        .arg(&arcs[0])
        .arg(&arcs[1])
        .arg(&bad)
        .arg("--jobs")
        .arg("2")
        .arg("-p")
        .arg("pw123")
        .arg("-o")
        .arg(&ex_base);
    let out = cmd.output().unwrap();
    assert!(!out.status.success());
    assert!(ex_base.join("alpha/alpha_dir/inner.txt").exists());
    assert!(ex_base.join("beta/beta_dir/inner.txt").exists());
}

#[test]
fn cli_bench_compares_formats_and_exports_reports() {
    let dir = tempdir().unwrap();
    let md = dir.path().join("bench.md");
    let csv = dir.path().join("bench.csv");
    let html = dir.path().join("bench.html");
    let json_report = dir.path().join("bench.json");

    let out = hzip()
        .args([
            "--json",
            "bench",
            "--small-files",
            "16",
            "--formats",
            "zip,tar.zst",
            "--presets",
            "fast,balanced",
            "--report",
            md.to_str().unwrap(),
            "--report",
            csv.to_str().unwrap(),
            "--report",
            html.to_str().unwrap(),
            "--report",
            json_report.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "bench failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let val: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("bench --json must emit one JSON object");
    assert!(
        val["zip_compress_ms"].is_u64(),
        "legacy baseline keys preserved"
    );
    let rows = val["comparison"]["rows"]
        .as_array()
        .expect("comparison rows");
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert!(row["archive_bytes"].as_u64().unwrap() > 0);
        assert!(row["ratio_percent"].as_f64().unwrap() > 0.0);
        assert!(row["compress_mb_s"].as_f64().unwrap() > 0.0);
        assert!(row["extract_ms"].as_f64().is_some());
    }

    assert!(fs::read_to_string(&md)
        .unwrap()
        .contains("| Format | Codec |"));
    assert_eq!(fs::read_to_string(&csv).unwrap().lines().count(), 5);
    let html_text = fs::read_to_string(&html).unwrap();
    assert!(html_text.contains("HyperZip Format &amp; Compression Level Benchmark"));
    assert!(html_text.contains(".tar.zst"));
    let json_rows: serde_json::Value =
        serde_json::from_slice(&fs::read(&json_report).unwrap()).unwrap();
    assert_eq!(json_rows["rows"].as_array().unwrap().len(), 4);
}

#[test]
fn cli_bench_explicit_levels_human_table_and_validation() {
    let out = hzip()
        .args([
            "bench",
            "--small-files",
            "8",
            "--formats",
            "zip",
            "--levels",
            "1,5",
            "--skip-extract",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "bench --levels failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("HyperZip Format & Level Benchmark"));
    assert!(stdout.contains("L1") && stdout.contains("L5"));
    assert!(stdout.contains("Best ratio:"));

    let bad = hzip()
        .args(["bench", "--small-files", "4", "--formats", "rar"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("read-only"));

    let conflict = hzip()
        .args(["bench", "--presets", "fast", "--levels", "1,3"])
        .output()
        .unwrap();
    assert!(!conflict.status.success());
}
