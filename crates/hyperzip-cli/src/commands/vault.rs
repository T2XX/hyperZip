use crate::cli::args::{PwCmd, VaultCmd};
use crate::util::ensure_vault_unlocked;
use anyhow::Result;
use hyperzip_core::vault::PasswordVault;

pub(crate) fn run_vault(action: VaultCmd, json_mode: bool) -> Result<()> {
    ensure_vault_unlocked()?;
    let mut vault = PasswordVault::open_default()?;
    match action {
        VaultCmd::Add { label, password } => {
            let id = vault.add(label, &password)?;
            if json_mode {
                println!("{}", serde_json::json!({"added_id": id}));
            } else {
                println!("Saved password to Windows DPAPI vault (id={id}).");
            }
        }
        VaultCmd::List => {
            let entries = vault.list();
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else if entries.is_empty() {
                println!("Password vault is empty.");
            } else {
                for e in entries {
                    println!("[#{}] {} (added {})", e.id, e.label, e.created_at);
                }
            }
        }
        VaultCmd::Remove { id } => {
            let ok = vault.remove(id)?;
            if json_mode {
                println!("{}", serde_json::json!({"removed": ok, "id": id}));
            } else if ok {
                println!("Removed password entry #{id}.");
            } else {
                println!("Entry #{id} not found.");
            }
        }
    }
    Ok(())
}

pub(crate) fn run_pw(action: PwCmd, json_mode: bool) -> Result<()> {
    match action {
        PwCmd::Gen {
            length,
            no_symbols,
            save_label,
        } => {
            let opts = hyperzip_core::PasswordGenOptions {
                length,
                symbols: !no_symbols,
                ..Default::default()
            };
            let pw = hyperzip_core::generate_strong_password(&opts);
            let report = hyperzip_core::evaluate_password_strength(&pw);
            if let Some(label) = save_label {
                ensure_vault_unlocked()?;
                let mut vault = PasswordVault::open_default()?;
                vault.add(label, &pw)?;
            }
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({
                        "password": pw.as_str(),
                        "strength": report,
                    })
                );
            } else {
                println!("{}", pw.as_str());
                eprintln!(
                    "Strength: {} ({}/100, {:.1} bits entropy)",
                    report.level.label_en(),
                    report.score,
                    report.entropy_bits
                );
            }
        }
        PwCmd::Check { password } => {
            let report = hyperzip_core::evaluate_password_strength(&password);
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Strength: {} ({}/100, {:.1} bits entropy)",
                    report.level.label_en(),
                    report.score,
                    report.entropy_bits
                );
                for w in &report.warnings {
                    println!("  [!] {w}");
                }
                for s in &report.suggestions {
                    println!("  [tip] {s}");
                }
            }
        }
    }
    Ok(())
}
