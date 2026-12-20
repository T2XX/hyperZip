//! Application configuration and portable mode persistence.

use crate::encoding::EncodingChoice;
use crate::security::SecurityPolicy;
use crate::types::CompressionPreset;
use hyperzip_win::cpu::CoreMode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

/// Persistent HyperZip V2.0 configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HyperConfig {
    pub theme: ThemeMode,
    pub default_encoding: EncodingChoice,
    pub default_preset: CompressionPreset,
    pub default_core_mode: CoreMode,
    pub smart_store_enabled: bool,
    pub smart_extract_enabled: bool,
    pub solid_type_cluster: bool,
    pub auto_try_vault: bool,
    pub security: SecurityPolicy,
    pub recent_archives: Vec<PathBuf>,
    pub auto_update_check: bool,
    pub update_channel: String,
}

impl Default for HyperConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            default_encoding: EncodingChoice::Auto,
            default_preset: CompressionPreset::Balanced,
            default_core_mode: CoreMode::All,
            smart_store_enabled: true,
            smart_extract_enabled: true,
            solid_type_cluster: true,
            auto_try_vault: true,
            security: SecurityPolicy::default(),
            recent_archives: Vec::new(),
            auto_update_check: true,
            update_channel: "stable".to_string(),
        }
    }
}

/// Check if HyperZip is running in Portable Mode (zero registry, same-dir persistence).
///
/// Activated when either:
/// - `portable.flag` or `hyperzip.portable` exists next to the executable, OR
/// - `hyperzip.json` exists next to the executable, OR
/// - environment variable `HYPERZIP_PORTABLE=1` is set.
pub fn is_portable_mode() -> bool {
    if std::env::var("HYPERZIP_PORTABLE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return true;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").exists()
                || dir.join("hyperzip.portable").exists()
                || dir.join("hyperzip.json").exists()
            {
                return true;
            }
        }
    }
    false
}

/// Resolve the data/config directory, honoring Portable Mode when active.
pub fn data_dir() -> PathBuf {
    if is_portable_mode() {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return dir.to_path_buf();
            }
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("HyperZip")
}

pub fn config_path() -> PathBuf {
    data_dir().join("hyperzip.json")
}

impl HyperConfig {
    pub fn load() -> Self {
        let path = config_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Self>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(path, json)
    }

    pub fn record_recent(&mut self, path: &Path) {
        let pb = path.to_path_buf();
        self.recent_archives.retain(|p| p != &pb);
        self.recent_archives.insert(0, pb);
        self.recent_archives.truncate(15);
    }
}
