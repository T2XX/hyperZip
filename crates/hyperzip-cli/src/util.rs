use anyhow::{Context, Result};
use hyperzip_core::config::HyperConfig;
use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::types::{ProgressCallback, ProgressEvent};
use hyperzip_core::vault::PasswordVault;
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;

pub(crate) fn make_progress_callback(json_mode: bool) -> ProgressCallback {
    Arc::new(move |ev: ProgressEvent| {
        if json_mode {
            #[derive(Serialize)]
            struct JsonProgress<'a> {
                event: &'static str,
                #[serde(flatten)]
                data: &'a ProgressEvent,
            }
            if let Ok(line) = serde_json::to_string(&JsonProgress {
                event: "progress",
                data: &ev,
            }) {
                println!("{line}");
            }
        } else {
            let mb_s = ev.speed_bytes_per_sec / (1024.0 * 1024.0);
            eprint!(
                "\r[{:>5.1}%] {:>6}/{:<6} ({:>6.1} MB/s) {}    ",
                ev.percent,
                ev.processed_entries,
                ev.total_entries,
                mb_s,
                truncate_str(&ev.current_item, 40)
            );
        }
    })
}

pub(crate) fn truncate_str(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        let tail: String = chars[chars.len() - (max_chars - 3)..].iter().collect();
        format!("...{tail}")
    }
}

pub(crate) fn format_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let f = b as f64;
    if f >= GB {
        format!("{:.2} GB", f / GB)
    } else if f >= MB {
        format!("{:.2} MB", f / MB)
    } else if f >= KB {
        format!("{:.2} KB", f / KB)
    } else {
        format!("{b} B")
    }
}

pub(crate) fn ensure_vault_unlocked() -> Result<()> {
    if HyperConfig::load().require_windows_hello_for_vault {
        PasswordVault::verify_with_windows_hello(
            "验证 Windows Hello 身份以访问 HyperZip 本地密码本",
        )?;
    }
    Ok(())
}

pub(crate) fn resolve_vault_auto_try(requested: bool) -> Result<bool> {
    if !requested {
        return Ok(false);
    }
    let cfg = HyperConfig::load();
    if !cfg.auto_try_vault {
        return Ok(false);
    }
    if cfg.require_windows_hello_for_vault {
        PasswordVault::verify_with_windows_hello(
            "验证 Windows Hello 身份以允许命令行访问本地密码本",
        )?;
    }
    Ok(true)
}

pub(crate) fn parse_encoding(s: &str) -> Result<EncodingChoice> {
    EncodingChoice::from_cli_str(s).with_context(|| {
        format!("Unknown encoding '{s}'. Supported: auto, utf-8, gbk, gb18030, shift-jis, big5, euc-kr, windows-1252")
    })
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
