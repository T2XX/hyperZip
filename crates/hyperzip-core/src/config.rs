//! Application configuration and portable mode persistence.

use crate::encoding::EncodingChoice;
use crate::security::SecurityPolicy;
use crate::types::{
    ArchiveFormat, CodecChoice, CompressOptions, CompressionPreset, OverwritePolicy,
};
use hyperzip_win::cpu::CoreMode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static FORCE_PORTABLE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

/// How extracted files that already exist on disk are handled.
/// `Ask` means the GUI prompts per extraction; headless/CLI paths fall back to `AutoRename`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractConflictPolicy {
    #[default]
    Ask,
    Overwrite,
    Skip,
    AutoRename,
}

impl ExtractConflictPolicy {
    /// Resolve to a concrete write policy; `Ask` uses `fallback` when no UI can prompt.
    pub fn resolve(self, fallback: OverwritePolicy) -> OverwritePolicy {
        match self {
            ExtractConflictPolicy::Ask => fallback,
            ExtractConflictPolicy::Overwrite => OverwritePolicy::Overwrite,
            ExtractConflictPolicy::Skip => OverwritePolicy::Skip,
            ExtractConflictPolicy::AutoRename => OverwritePolicy::AutoRename,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    #[default]
    ZhCn,
    EnUs,
    JaJp,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::ZhCn, Language::EnUs, Language::JaJp];

    pub fn code(&self) -> &'static str {
        match self {
            Language::ZhCn => "zh-CN",
            Language::EnUs => "en-US",
            Language::JaJp => "ja-JP",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Language::ZhCn => "简体中文",
            Language::EnUs => "English",
            Language::JaJp => "日本語",
        }
    }
}

/// A user-defined Windows Explorer context-menu entry.
///
/// Rendered inside the HyperZip cascading submenu (or, when `submenu` is set,
/// inside a second-level submenu of that name). `verb` must be a stable unique
/// key used as the registry leaf name (`...\shell\HyperZip\shell\<verb>`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellCustomItem {
    /// Stable unique verb key (registry leaf name). Lowercase alnum + underscore.
    pub verb: String,
    /// Displayed MUIVerb label shown in the context menu.
    pub label: String,
    /// Optional custom Icon path (e.g. `"C:\\path\\app.exe,0"`). Empty = default.
    #[serde(default)]
    pub icon: String,
    /// Command line template. `%1` is replaced by the selected file/folder path.
    /// Use the GUI exe flags (`--smart-extract`, `--add-zip`, ...) or any program.
    pub command: String,
    /// If `true`, only visible on files (not folders). Default: visible on both.
    #[serde(default)]
    pub files_only: bool,
    /// Optional second-level submenu group name. Empty = top-level HyperZip submenu.
    #[serde(default)]
    pub submenu: String,
    /// Whether this item is currently enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ShellCustomItem {
    fn default() -> Self {
        Self {
            verb: String::new(),
            label: String::new(),
            icon: String::new(),
            command: String::new(),
            files_only: false,
            submenu: String::new(),
            enabled: true,
        }
    }
}

/// User-controlled override for one of HyperZip's **built-in** context-menu verbs.
///
/// `verb` must match one of the known built-in keys (`01_smart_extract`,
/// `02_extract_here`, `03_extract_to`, `04_add_zip`, `05_add_7z`, `06_add_custom`,
/// `07_hash`, `08_open_gui`). The user can then:
/// - toggle `enabled` (hide the verb without unregistering everything),
/// - reorder via `order` (lower = earlier in the menu),
/// - assign `submenu` to nest the leaf under a second-level cascading group
///   (empty = top-level HyperZip submenu).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinShellItemOverride {
    /// One of the known built-in verb keys listed above.
    pub verb: String,
    /// Whether this built-in verb should appear in the menu.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Display order. Lower value = earlier. Defaults are the 01..08 prefixes.
    #[serde(default)]
    pub order: u32,
    /// Optional second-level submenu group name. Empty = top-level HyperZip submenu.
    #[serde(default)]
    pub submenu: String,
}

impl Default for BuiltinShellItemOverride {
    fn default() -> Self {
        Self {
            verb: String::new(),
            enabled: true,
            order: 0,
            submenu: String::new(),
        }
    }
}

/// A reusable compression configuration template shared by GUI and CLI (`hyperzip.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompressTemplate {
    pub name: String,
    pub format: ArchiveFormat,
    #[serde(default)]
    pub preset: CompressionPreset,
    #[serde(default)]
    pub codec: CodecChoice,
    #[serde(default)]
    pub level: Option<i32>,
    #[serde(default)]
    pub split_volume_size: Option<u64>,
    #[serde(default = "default_true")]
    pub smart_store: bool,
    #[serde(default = "default_true")]
    pub solid_type_cluster: bool,
    #[serde(default)]
    pub encrypt_headers: bool,
    #[serde(default)]
    pub privacy_mode: bool,
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    #[serde(default)]
    pub respect_gitignore: bool,
}

impl CompressTemplate {
    /// Apply this template's settings onto a `CompressOptions` value.
    pub fn apply_to_options(&self, opts: &mut CompressOptions) {
        opts.format = Some(self.format);
        opts.preset = self.preset;
        opts.codec = self.codec;
        opts.level = self.level;
        opts.split_volume_size = self.split_volume_size;
        opts.smart_store = self.smart_store;
        opts.solid_type_cluster = self.solid_type_cluster;
        opts.encrypt_headers = self.encrypt_headers;
        opts.privacy_mode = self.privacy_mode;
        opts.exclude_patterns = self.exclude_patterns.clone();
        opts.respect_gitignore = self.respect_gitignore;
    }

    /// Build a named template from existing `CompressOptions`.
    pub fn from_options(
        name: impl Into<String>,
        format: ArchiveFormat,
        opts: &CompressOptions,
    ) -> Self {
        Self {
            name: name.into(),
            format,
            preset: opts.preset,
            codec: opts.codec,
            level: opts.level,
            split_volume_size: opts.split_volume_size,
            smart_store: opts.smart_store,
            solid_type_cluster: opts.solid_type_cluster,
            encrypt_headers: opts.encrypt_headers,
            privacy_mode: opts.privacy_mode,
            exclude_patterns: opts.exclude_patterns.clone(),
            respect_gitignore: opts.respect_gitignore,
        }
    }
}

/// Persistent HyperZip configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HyperConfig {
    pub theme: ThemeMode,
    #[serde(default)]
    pub language: Language,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Appearance color preference: "auto" | "light" | "dark".
    #[serde(default)]
    pub color_mode: String,
    /// Theme preset id (see the preset list in `crates/hyperzip-gui/src/ui/theme.rs`).
    #[serde(default = "default_theme_preset")]
    pub theme_preset: String,
    /// Optional accent color override (`#rrggbb`); empty = use the preset accent.
    #[serde(default)]
    pub theme_accent: String,
    /// Optional window backdrop material override: "" (auto/default Mica) | "mica" | "mica-alt" | "acrylic" | "none".
    #[serde(default)]
    pub theme_material: String,
    /// Background tint family: "default" | "accent" | "deep-blue" | "frost" | "warm-paper".
    #[serde(default = "default_theme_tint")]
    pub theme_tint: String,
    /// When true and `theme_accent` is empty, follow Windows system accent color if available.
    #[serde(default = "default_true")]
    pub theme_sync_system_accent: bool,
    /// Card / widget corner radius in pixels (0–24).
    #[serde(default = "default_theme_radius")]
    pub theme_radius: u8,
    /// Translucent window background opacity (0.25–1.0).
    #[serde(default = "default_theme_opacity")]
    pub theme_opacity: f32,
    /// Archive table row height in pixels (22–44).
    #[serde(default = "default_theme_row_height")]
    pub theme_row_height: u8,
    /// Base UI font size in pixels (11.0–18.0).
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    pub default_encoding: EncodingChoice,
    pub default_preset: CompressionPreset,
    pub default_core_mode: CoreMode,
    pub smart_store_enabled: bool,
    pub smart_extract_enabled: bool,
    #[serde(default)]
    pub delete_archive_after_extract: bool,
    /// Existing-file conflict policy for GUI extractions (default: ask).
    #[serde(default)]
    pub extract_conflict_policy: ExtractConflictPolicy,
    pub solid_type_cluster: bool,
    pub auto_try_vault: bool,
    /// Run the integrity health check automatically when an archive is opened.
    #[serde(default = "default_true")]
    pub auto_health_check: bool,
    /// Also verify large entries (> 32 MB) during the automatic health check.
    /// Disabled by default so opening multi-GB archives stays fast; a manual
    /// re-check always verifies every entry.
    #[serde(default)]
    pub auto_health_check_large_files: bool,
    /// Require Windows Hello (biometric/PIN) verification before unlocking/managing the Password Vault.
    #[serde(default)]
    pub require_windows_hello_for_vault: bool,
    pub security: SecurityPolicy,
    #[serde(default)]
    pub recent_archives: Vec<PathBuf>,
    /// Whether opening archives adds them to the recent-archives list.
    #[serde(default = "default_true")]
    pub record_recent_archives: bool,
    pub auto_update_check: bool,
    pub update_channel: String,
    /// User-defined context-menu entries, injected into the HyperZip cascading submenu.
    #[serde(default)]
    pub shell_custom_items: Vec<ShellCustomItem>,
    /// Per-built-in-verb overrides (enabled / order / submenu group).
    #[serde(default)]
    pub shell_builtin_overrides: Vec<BuiltinShellItemOverride>,
    /// Archive extensions the user assigned to HyperZip as the default handler
    /// (e.g. `".zip"`). Re-applied on GUI start so associations follow executable updates.
    #[serde(default)]
    pub default_archive_exts: Vec<String>,

    // ---- Task queue (background batch) settings ----
    /// Maximum number of compress/extract tasks allowed to run in parallel.
    /// `1` = serial queue (default). Higher values enable concurrent execution.
    #[serde(default = "default_queue_max_concurrent")]
    pub queue_max_concurrent: usize,
    /// Optional per-task speed limit in MB/s (`0` = unlimited).
    #[serde(default)]
    pub queue_speed_limit_mb: u32,
    /// CPU core scheduling mode for background queue tasks.
    #[serde(default)]
    pub queue_core_mode: CoreMode,
    /// Show a Windows Toast notification when a queue task finishes.
    #[serde(default = "default_true")]
    pub queue_notify_on_done: bool,
    /// Automatically shut down the machine after every queue task has finished.
    #[serde(default)]
    pub queue_auto_shutdown_on_done: bool,
    /// Saved compression configuration templates shared between GUI and CLI.
    #[serde(default)]
    pub compress_templates: Vec<CompressTemplate>,
}

fn default_queue_max_concurrent() -> usize {
    1
}

fn default_ui_scale() -> f32 {
    1.0
}

fn default_theme_preset() -> String {
    "win11-mica".to_string()
}

fn default_theme_tint() -> String {
    "default".to_string()
}

fn default_theme_radius() -> u8 {
    12
}

fn default_theme_opacity() -> f32 {
    0.78
}

fn default_theme_row_height() -> u8 {
    30
}

fn default_ui_font_size() -> f32 {
    13.5
}

impl Default for HyperConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            language: Language::ZhCn,
            ui_scale: 1.0,
            color_mode: "auto".to_string(),
            theme_preset: default_theme_preset(),
            theme_accent: String::new(),
            theme_material: String::new(),
            theme_tint: default_theme_tint(),
            theme_sync_system_accent: true,
            theme_radius: default_theme_radius(),
            theme_opacity: default_theme_opacity(),
            theme_row_height: default_theme_row_height(),
            ui_font_size: default_ui_font_size(),
            default_encoding: EncodingChoice::Auto,
            default_preset: CompressionPreset::Balanced,
            default_core_mode: CoreMode::All,
            smart_store_enabled: true,
            smart_extract_enabled: true,
            delete_archive_after_extract: false,
            extract_conflict_policy: ExtractConflictPolicy::Ask,
            solid_type_cluster: true,
            auto_try_vault: true,
            auto_health_check: true,
            auto_health_check_large_files: false,
            require_windows_hello_for_vault: false,
            security: SecurityPolicy::default(),
            recent_archives: Vec::new(),
            record_recent_archives: true,
            auto_update_check: true,
            update_channel: "stable".to_string(),
            shell_custom_items: Vec::new(),
            shell_builtin_overrides: Vec::new(),
            default_archive_exts: Vec::new(),
            queue_max_concurrent: default_queue_max_concurrent(),
            queue_speed_limit_mb: 0,
            queue_core_mode: CoreMode::All,
            queue_notify_on_done: true,
            queue_auto_shutdown_on_done: false,
            compress_templates: Vec::new(),
        }
    }
}

/// Explicitly force portable mode on/off in the current process (safe alternative to mutating env).
pub fn set_portable_mode(enabled: bool) {
    FORCE_PORTABLE.store(enabled, Ordering::Relaxed);
}

/// Check if HyperZip is running in Portable Mode (zero registry, same-dir persistence).
///
/// Activated when either:
/// - `set_portable_mode(true)` was called in-process (e.g. `--portable`), OR
/// - `portable.flag` or `hyperzip.portable` exists next to the executable, OR
/// - `hyperzip.json` exists next to the executable, OR
/// - environment variable `HYPERZIP_PORTABLE=1` is set.
pub fn is_portable_mode() -> bool {
    if FORCE_PORTABLE.load(Ordering::Relaxed) {
        return true;
    }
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
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, json)
    }

    pub fn record_recent(&mut self, path: &Path) {
        if !self.record_recent_archives {
            return;
        }
        let pb = path.to_path_buf();
        self.recent_archives.retain(|p| p != &pb);
        self.recent_archives.insert(0, pb);
        self.recent_archives.truncate(15);
    }

    pub fn find_template(&self, name: &str) -> Option<&CompressTemplate> {
        self.compress_templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn upsert_template(&mut self, template: CompressTemplate) {
        if let Some(existing) = self
            .compress_templates
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&template.name))
        {
            *existing = template;
        } else {
            self.compress_templates.push(template);
        }
    }

    pub fn remove_template(&mut self, name: &str) -> bool {
        let before = self.compress_templates.len();
        self.compress_templates
            .retain(|t| !t.name.eq_ignore_ascii_case(name));
        self.compress_templates.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_without_theme_opacity_uses_default() {
        let mut value = serde_json::to_value(HyperConfig::default()).unwrap();
        value.as_object_mut().unwrap().remove("theme_opacity");
        value.as_object_mut().unwrap().remove("theme_tint");
        value.as_object_mut().unwrap().remove("ui_font_family");
        value.as_object_mut().unwrap().remove("mono_font_family");
        value.as_object_mut().unwrap().remove("ui_font_size");
        let cfg: HyperConfig = serde_json::from_value(value).unwrap();
        assert!((cfg.theme_opacity - 0.78).abs() < 1e-6);
        assert_eq!(cfg.theme_tint, "default");
        assert!((cfg.ui_font_size - 13.5).abs() < 1e-6);
    }
}
