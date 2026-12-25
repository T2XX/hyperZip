use crate::cli::args::Sm2Cmd;
use anyhow::{Context, Result};
use hyperzip_core::types::CancelToken;
use std::path::PathBuf;

pub(crate) fn run(action: Sm2Cmd, json_mode: bool, cancel: &CancelToken) -> Result<()> {
    match action {
        Sm2Cmd::Keygen { dist_id } => {
            let kp = hyperzip_core::sm2_sign::generate_sm2_keypair(dist_id.as_deref())?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&kp)?);
            } else {
                println!("SM2 Keypair generated (dist_id = {}):", kp.dist_id);
                println!("  Secret key (keep safe): {}", kp.secret_key_hex.as_str());
                println!("  Public key (SEC1 hex):  {}", kp.public_key_hex);
            }
        }
        Sm2Cmd::Sign {
            file,
            key_file,
            secret_key_stdin,
            secret_key,
            dist_id,
            output,
        } => {
            use zeroize::Zeroizing;
            let key_hex: Zeroizing<String> = if let Some(kf) = key_file {
                let raw = std::fs::read_to_string(&kf)
                    .with_context(|| format!("Failed to read SM2 key file {}", kf.display()))?;
                Zeroizing::new(raw.trim().to_string())
            } else if secret_key_stdin {
                let mut buf = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)
                    .context("Failed to read SM2 private key from stdin")?;
                Zeroizing::new(buf.trim().to_string())
            } else if let Some(sk) = secret_key {
                Zeroizing::new(sk.trim().to_string())
            } else {
                anyhow::bail!(
                    "Missing SM2 secret key. Provide --key-file <path>, --secret-key-stdin, or set HYPERZIP_SM2_SECRET_KEY (or --secret-key)."
                );
            };
            if key_hex.is_empty() {
                anyhow::bail!("SM2 secret key is empty");
            }
            let out_path = output.unwrap_or_else(|| {
                let mut s = file.as_os_str().to_os_string();
                s.push(".sm2");
                PathBuf::from(s)
            });
            let env = hyperzip_core::sm2_sign::sign_file_sm2(
                &file,
                key_hex.as_str(),
                dist_id.as_deref(),
                Some(&out_path),
                Some(cancel),
            )?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&env)?);
            } else {
                println!("Signed {} -> {}", file.display(), out_path.display());
                println!("  SM3 digest: {}", env.sm3_digest);
                println!("  Public key: {}", env.public_key_hex);
            }
        }
        Sm2Cmd::Verify {
            file,
            sig,
            public_key,
        } => {
            let sig_path = sig.unwrap_or_else(|| {
                let mut s = file.as_os_str().to_os_string();
                s.push(".sm2");
                PathBuf::from(s)
            });
            let report = hyperzip_core::sm2_sign::verify_file_sm2(
                &file,
                &sig_path,
                public_key.as_deref(),
                Some(cancel),
            )?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else if report.ok {
                println!("SM2-SM3 verification PASSED: {}", file.display());
            } else {
                println!(
                    "SM2-SM3 verification FAILED: {}",
                    report.error.as_deref().unwrap_or("unknown error")
                );
            }
            if !report.ok {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}
