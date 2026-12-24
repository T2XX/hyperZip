//! HyperZip Native GPU-Accelerated Desktop Application (`egui` / `eframe`).
//!
//! Features:
//! - Million-entry virtual scrolling table (`TableBuilder::body().rows(...)`)
//! - Live substring & regex filtering + sorting + directory navigation
//! - Instant Spacebar / double-click preview (code syntax highlighting, JSON/XML, Markdown, Images, Hex)
//! - Native Windows virtual file stream drag-and-drop (`IDataObject` + `DoDragDrop`)
//! - Windows `ITaskbarList3` progress bar sync & dark/light theme adaptation
//! - Full dialogs: Create Archive (4 presets, codecs, Smart Store, AES-256, Split Volumes, PAR2 Recovery),
//!   Hash Verifier (BLAKE3/SHA-256/CRC32 + manifest), PAR2 Recovery/Repair, DPAPI Password Vault,
//!   Settings & Win11 Shell Integration, 1M-Entry Virtual List Benchmark Mode.

pub(crate) use crate::ui::preview::{build_preview, PreviewContent, PreviewMode, MAX_PREVIEW_BYTES};
pub(crate) use crossbeam_channel::{unbounded, Receiver, Sender};
pub(crate) use egui::{Color32, Context, Key, RichText, Ui};
pub(crate) use egui_extras::{Column, TableBuilder};
pub(crate) use hyperzip_core::config::{HyperConfig, ThemeMode};
pub(crate) use hyperzip_core::diff::{ArchiveDiffReport, DiffKind, DiffOptions};
pub(crate) use hyperzip_core::encoding::{redecode_entries, EncodingChoice};
pub(crate) use hyperzip_core::hash::{self, FileHashes, HashAlgorithm, ManifestVerifyReport};
pub(crate) use hyperzip_core::health::HealthReport;
pub(crate) use hyperzip_core::par2::{self, Par2CreateReport, Par2RepairReport, Par2VerifyReport};
pub(crate) use hyperzip_core::types::{
    ArchiveEntry, ArchiveInfo, CancelToken, CodecChoice, CompressOptions, CompressionPreset,
    ExtractOptions, FaultPolicy, OverwritePolicy, ProgressCallback, ProgressEvent, RepairReport,
};
pub(crate) use hyperzip_core::vault::{PasswordVault, VaultEntrySummary};
pub(crate) use hyperzip_core::{CompressReport, HyperEngine};
pub(crate) use hyperzip_win::cpu::{detect_cpu_topology, detect_simd, CoreMode, CpuTopology, SimdCapabilities};
pub(crate) use hyperzip_win::drag_drop::{start_virtual_file_drag, VirtualDragItem};
pub(crate) use hyperzip_win::taskbar::{TaskbarProgress, TaskbarState};
pub(crate) use hyperzip_win::theme::is_system_dark_mode;
pub(crate) use std::collections::HashSet;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::Arc;
pub(crate) use std::time::Instant;

pub(crate) use crate::filter::{CompiledFilter, EntryTypeFilter, FilterOptions};
mod helpers;
pub(crate) mod queue;
mod worker;
pub(crate) use worker::{ratio_percent, short_name};

pub(crate) use helpers::{
    compute_unique_archive_path, compute_unique_archive_path_for_many, fmt_bytes, open_in_explorer,
};
pub(crate) use queue::{QueueOp, QueueTask, QueueTaskState, QueueWorkerMsg};
/// Launch action parsed from command-line arguments (including Windows Explorer context menu verbs).
#[derive(Debug, Clone)]
pub enum LaunchAction {
    Normal,
    RegisterShellSilent,
    UnregisterShellSilent,
    SmartExtract(Vec<PathBuf>),
    ExtractHere(Vec<PathBuf>),
    ExtractTo(Vec<PathBuf>),
    ExtractToDest { archives: Vec<PathBuf>, dest: PathBuf },
    QuickAddZip(Vec<PathBuf>),
    QuickAdd7z(Vec<PathBuf>),
    AddDialog(Vec<PathBuf>),
    HashFiles(Vec<PathBuf>),
    /// One or more bare paths passed on the command line (typically a Windows drag-and-drop
    /// onto the exe icon). The batch is classified in `dispatch_launch_action`: known archive
    /// files are opened, everything else is presented as a "compress these files" task.
    OpenPaths(Vec<PathBuf>),
}

/// Result of one in-archive content match (used by the full-text "find" feature).
#[derive(Debug, Clone)]
pub(crate) struct ContentHit {
    /// Index into `HyperZipApp::entries` of the file containing the match.
    pub(crate) entry_index: usize,
    /// Human-readable entry path inside the archive.
    pub(crate) path: String,
    /// A small line fragment surrounding the first match (for quick scanning).
    pub(crate) snippet: String,
    /// 1-based line number of the first match within the entry.
    pub(crate) line: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuickTaskKind {
    SmartExtract,
    ExtractHere,
    ExtractToDest,
    QuickAddZip,
    QuickAdd7z,
}

/// User choice when dropping files into a read-only container (e.g. .rar).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadonlyDropChoice {
    /// Repack original read-only archive into a writable .7z (dropped files merged in).
    RepackWithDropped,
    /// Repack original read-only archive into a writable .7z (no dropped files).
    RepackAlone,
    /// Dismiss the modal and compress the dropped files as a separate new archive.
    CompressSeparately,
}

/// Rubber-band (drag box) multi-selection state for the archive entry table.
#[derive(Default)]
pub(crate) struct DragSelectState {
    pub(crate) active: bool,
    pub(crate) start: egui::Pos2,
    pub(crate) current: egui::Pos2,
    pub(crate) flip_mode: bool,
    pub(crate) snapshot: HashSet<usize>,
    pub(crate) body_rect: Option<egui::Rect>,
    pub(crate) row0_vis: usize,
    pub(crate) row0_top: f32,
    pub(crate) row_step: f32,
    pub(crate) row_height: f32,
    pub(crate) rendered_rows: usize,
    pub(crate) total_rows: usize,
}

#[derive(Clone)]
pub(crate) struct PendingExtractConflict {
    pub(crate) archive_path: PathBuf,
    pub(crate) dest: PathBuf,
    pub(crate) smart: bool,
    pub(crate) selected_entries: Vec<String>,
    pub(crate) count: usize,
    pub(crate) conflicts: Vec<String>,
    /// True when the pending operation should be pushed into the background queue
    /// instead of running immediately (queue extract path).
    pub(crate) to_queue: bool,
    /// Full request-level options captured when the request was made (queue path).
    pub(crate) extract_opts: Option<ExtractOptions>,
}

/// A background `modify_archive` request captured so the user can retry it after a
/// security-shield / bomb-size block, mirroring the shared security-bypass flow.
#[derive(Clone)]
pub(crate) struct PendingExtractRetry {
    pub(crate) archive_path: PathBuf,
    pub(crate) dest: PathBuf,
    pub(crate) smart: bool,
    pub(crate) selected_entries: Vec<String>,
    pub(crate) overwrite_policy: OverwritePolicy,
}

/// Action executed when the user confirms the generic modal (`showConfirm` parity).
pub(crate) enum ConfirmAction {
    /// Delete the given entry paths from the currently open archive.
    DeleteEntries(Vec<String>),
    /// "Extract everything anyway" from the risk panel.
    ExtractAllAnyway,
    /// Retry the blocked extraction with the security shield relaxed.
    SecurityBypass(Box<PendingExtractRetry>),
    /// Close the settings dialog and discard unsaved shell-menu edits.
    DiscardShellChanges,
}

/// Pending generic confirmation modal (Standard `showConfirm`).
pub(crate) struct ConfirmState {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) action: ConfirmAction,
}

/// Pending generic feedback modal (Standard `showFeedback`).
pub(crate) struct FeedbackState {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) is_error: bool,
}

/// Action executed when the user submits the generic prompt modal (`showPrompt` parity).
pub(crate) enum PromptAction {
    /// Assign the built-in shell verb into a brand-new submenu group.
    NewShellGroup(String),
    /// Edit the open archive's comment (empty = remove it).
    EditArchiveComment,
}

/// Pending generic prompt (single-line text) modal.
pub(crate) struct PromptState {
    pub(crate) title: String,
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) action: PromptAction,
}

pub(crate) struct ConfirmNewFolderState {
    pub(crate) suggested_folder: String,
    pub(crate) is_desktop: bool,
    pub(crate) scanning: bool,
    pub(crate) summary: Option<hyperzip_core::formats::ArchiveRootSummary>,
}

pub(crate) fn is_desktop_dir(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name == "desktop" || name == "桌面"
}

pub(crate) struct QuickTaskState {
    pub(crate) title: String,
    pub(crate) source_paths: Vec<PathBuf>,
    pub(crate) dest_path: PathBuf,
    pub(crate) kind: QuickTaskKind,
    pub(crate) result_path: Option<PathBuf>,
    pub(crate) reveal_file: bool,
    pub(crate) completed_at: Option<Instant>,
    pub(crate) auto_close: bool,
    pub(crate) password_needed: bool,
    pub(crate) confirm_new_folder: Option<ConfirmNewFolderState>,
}

pub(crate) enum WorkerMsg {
    Progress(ProgressEvent),
    ArchiveLoaded {
        info: ArchiveInfo,
        entries: Arc<Vec<ArchiveEntry>>,
        name_lower: Arc<Vec<String>>,
        risk_report: ArchiveRiskReport,
    },
    /// Background filter/sort pass finished. `seq` guards against stale results.
    FilterSortDone {
        seq: u64,
        indices: Vec<usize>,
    },
    /// Encoding re-decode finished on a worker thread.
    EntriesRedecoded {
        entries: Arc<Vec<ArchiveEntry>>,
        name_lower: Arc<Vec<String>>,
        risk_report: ArchiveRiskReport,
        detected: String,
    },
    OperationDone {
        message: String,
        result_path: Option<PathBuf>,
        reveal_file: bool,
    },
    RepairDone(RepairReport),
    /// In-archive add/delete finished; the archive should be reopened.
    ModifyDone {
        archive: PathBuf,
        message: String,
    },
    /// In-archive add/delete failed.
    ModifyFailed {
        archive: PathBuf,
        error: String,
    },
    HashDone(FileHashes),
    HashBatchDone,
    /// Checksum manifest written to disk on a worker thread.
    HashManifestExported {
        path: PathBuf,
        count: usize,
    },
    ManifestDone(ManifestVerifyReport),
    Par2CreateDone(Par2CreateReport),
    Par2VerifyDone(Par2VerifyReport),
    Par2RepairDone(Par2RepairReport),
    HealthDone {
        seq: u64,
        report: HealthReport,
    },
    HealthFailed {
        seq: u64,
        error: String,
    },
    DiffDone(ArchiveDiffReport),
    DiffFailed(String),
    PatchDone(CompressReport),
    ClipboardCopyDone(usize),
    ClipboardCopyFailed(String),
    Error(String),
    /// Streaming in-archive content search progress (one file scanned).
    ContentSearchProgress {
        scanned: usize,
        total: usize,
    },
    /// A new in-archive content match, streamed as soon as a file yields a hit.
    ContentSearchHit(ContentHit),
    /// In-archive content search finished cleanly.
    ContentSearchDone,
    /// Quick root-layout scan result for the single-file extract new-folder prompt.
    ExtractRootSummary(Option<hyperzip_core::formats::ArchiveRootSummary>),
    /// Background preview read finished.
    PreviewLoaded {
        seq: u64,
        entry_idx: usize,
        path: String,
        size: u64,
        result: Result<Vec<u8>, String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveDialog {
    None,
    Compress,
    Hash,
    Recovery,
    Diff,
    Settings,
    PasswordPrompt,
    MissingVolumeRelocate,
    ExtractConflict,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    General,
    Appearance,
    Security,
    Vault,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortColumn {
    Name,
    Size,
    Packed,
    Ratio,
    Method,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchScope {
    Folder,
    Subfolders,
    Archive,
}

impl SearchScope {
    pub(crate) fn label(self, lang: hyperzip_core::config::Language) -> &'static str {
        match self {
            SearchScope::Folder => match lang {
                hyperzip_core::config::Language::ZhCn => "当前文件夹",
                hyperzip_core::config::Language::EnUs => "Current folder",
                hyperzip_core::config::Language::JaJp => "現在のフォルダー",
            },
            SearchScope::Subfolders => match lang {
                hyperzip_core::config::Language::ZhCn => "含子文件夹",
                hyperzip_core::config::Language::EnUs => "Include subfolders",
                hyperzip_core::config::Language::JaJp => "サブフォルダーを含む",
            },
            SearchScope::Archive => match lang {
                hyperzip_core::config::Language::ZhCn => "整个压缩包",
                hyperzip_core::config::Language::EnUs => "Entire archive",
                hyperzip_core::config::Language::JaJp => "アーカイブ全体",
            },
        }
    }
}

#[derive(Clone)]
pub(crate) struct RiskEntry {
    pub(crate) path: String,
    pub(crate) level: hyperzip_core::RiskLevel,
    pub(crate) reasons: Vec<hyperzip_core::FileRiskKind>,
    pub(crate) summary_zh: String,
    pub(crate) summary_en: String,
}

impl RiskEntry {
    /// Localized risk summary (Japanese falls back to the English text, which the
    /// core layer always provides).
    pub(crate) fn summary(&self, lang: hyperzip_core::config::Language) -> &str {
        match lang {
            hyperzip_core::config::Language::ZhCn => &self.summary_zh,
            hyperzip_core::config::Language::EnUs
            | hyperzip_core::config::Language::JaJp => &self.summary_en,
        }
    }
}

#[derive(Clone)]
pub(crate) struct ArchiveRiskReport {
    pub(crate) critical_count: usize,
    pub(crate) warning_count: usize,
    pub(crate) flagged: Vec<RiskEntry>,
}

impl HyperZipApp {
    /// Risk findings currently visible under the configured security display options.
    pub(crate) fn visible_risk_report(&self) -> Option<ArchiveRiskReport> {
        let rep = self.risk_report.as_ref()?;
        let policy = &self.config.security;
        let flagged: Vec<RiskEntry> = rep
            .flagged
            .iter()
            .filter(|r| hyperzip_core::is_risk_visible(r.level, &r.reasons, policy))
            .cloned()
            .collect();
        let critical_count = flagged
            .iter()
            .filter(|r| r.level == hyperzip_core::RiskLevel::Critical)
            .count();
        Some(ArchiveRiskReport {
            critical_count,
            warning_count: flagged.len() - critical_count,
            flagged,
        })
    }
}

#[derive(Clone)]
pub(crate) struct AdvSearchState {
    pub(crate) include: String,
    pub(crate) phrase: String,
    pub(crate) exclude: String,
    pub(crate) ext: String,
    pub(crate) path: String,
    pub(crate) size_op: String,
    pub(crate) size_val: String,
    pub(crate) size_unit: String,
    pub(crate) size_val2: String,
    pub(crate) size_unit2: String,
    pub(crate) pisize_op: String,
    pub(crate) pisize_val: String,
    pub(crate) pisize_unit: String,
    pub(crate) pisize_val2: String,
    pub(crate) pisize_unit2: String,
    pub(crate) date_mode: String,
    pub(crate) date_from: String,
    pub(crate) date_to: String,
    pub(crate) kind: EntryTypeFilter,
    pub(crate) case_sensitive: bool,
    pub(crate) fullpath: bool,
    pub(crate) regex: bool,
    pub(crate) extra_tokens: Vec<String>,
}

/// 界面缩放变更后的待确认状态：倒计时结束前用户未点击「保留」则自动恢复上一挡位，
/// 防止缩放挡位选错导致界面无法操作。
#[derive(Clone, Copy)]
pub(crate) struct PendingScaleConfirm {
    pub(crate) applied: f32,
    pub(crate) previous: f32,
    pub(crate) deadline: Instant,
}

impl Default for AdvSearchState {
    fn default() -> Self {
        Self {
            include: String::new(),
            phrase: String::new(),
            exclude: String::new(),
            ext: String::new(),
            path: String::new(),
            size_op: String::new(),
            size_val: String::new(),
            size_unit: "mb".to_string(),
            size_val2: String::new(),
            size_unit2: "mb".to_string(),
            pisize_op: String::new(),
            pisize_val: String::new(),
            pisize_unit: "mb".to_string(),
            pisize_val2: String::new(),
            pisize_unit2: "mb".to_string(),
            date_mode: String::new(),
            date_from: String::new(),
            date_to: String::new(),
            kind: EntryTypeFilter::All,
            case_sensitive: false,
            fullpath: false,
            regex: false,
            extra_tokens: Vec::new(),
        }
    }
}

pub struct HyperZipApp {
    pub(crate) config: HyperConfig,
    pub(crate) simd: SimdCapabilities,
    pub(crate) topo: CpuTopology,
    pub(crate) taskbar: TaskbarProgress,

    // Current archive state
    pub(crate) current_path: Option<PathBuf>,
    pub(crate) archive_info: Option<ArchiveInfo>,
    pub(crate) entries: Arc<Vec<ArchiveEntry>>,
    pub(crate) entry_name_lower: Arc<Vec<String>>,
    pub(crate) filtered_indices: Vec<usize>,
    pub(crate) filter_seq: u64,
    pub(crate) filter_pending: bool,
    /// Whether the in-flight filter pass should show loading indicators.
    /// Pure re-sorts keep this false so the UI never flashes a spinner/progress bar.
    pub(crate) filter_progress: bool,
    pub(crate) filter_debounce_deadline: Option<Instant>,
    pub(crate) search_focus_requested: bool,
    pub(crate) content_search_hint_at: Option<Instant>,
    pub(crate) pending_scale_confirm: Option<PendingScaleConfirm>,
    pub(crate) selected_indices: HashSet<usize>,
    pub(crate) last_selected_row: Option<usize>,
    pub(crate) drag_out_guard: bool,
    pub(crate) drag_select: DragSelectState,

    // Search, sorting & encoding
    pub(crate) search_query: String,
    pub(crate) filter_type: EntryTypeFilter,
    pub(crate) filter_case_sensitive: bool,
    pub(crate) filter_match_path: bool,
    pub(crate) use_regex: bool,
    pub(crate) show_filter_help: bool,
    pub(crate) sort_col: SortColumn,
    pub(crate) sort_asc: bool,
    pub(crate) encoding: EncodingChoice,
    pub(crate) session_password: String,
    pub(crate) show_session_password: bool,
    pub(crate) remember_session_password: bool,
    pub(crate) password_clip_checked: bool,
    pub(crate) password_clip_hint: String,

    // Standard-layout navigation / search options / pre-extract risk scan
    pub(crate) current_dir: String,
    pub(crate) search_scope: SearchScope,
    pub(crate) sf_size: String,
    pub(crate) sf_date: String,
    pub(crate) show_search_opts: bool,
    pub(crate) menu_advanced_open: bool,
    pub(crate) risk_report: Option<ArchiveRiskReport>,
    pub(crate) risk_panel_open: bool,
    pub(crate) adv_search_open: bool,
    pub(crate) adv: AdvSearchState,
    pub(crate) repack_modal_open: bool,
    pub(crate) repack_format_7z: bool,
    /// Phase 3.5: repack dictionary size (MB), 1..=128, default 32.
    pub(crate) repack_dict_mb: u32,

    // Full-text content search (7-Zip "find in archive" style, streaming & non-fully-extracted)
    pub(crate) content_search_active: bool,
    pub(crate) content_query: String,
    pub(crate) content_search_hits: Vec<ContentHit>,
    pub(crate) content_search_done: bool,
    pub(crate) content_search_scanned: usize,
    pub(crate) content_search_total: usize,

    // Preview modal
    pub(crate) show_preview: bool,
    pub(crate) preview_content: Option<PreviewContent>,
    pub(crate) preview_entry_idx: Option<usize>,
    pub(crate) preview_mode: Option<PreviewMode>,
    pub(crate) preview_loading: bool,
    pub(crate) preview_seq: u64,

    // Background task & progress
    pub(crate) tx: Sender<WorkerMsg>,
    pub(crate) rx: Receiver<WorkerMsg>,
    pub(crate) busy: bool,
    pub(crate) busy_label: String,
    pub(crate) progress: Option<ProgressEvent>,
    pub(crate) cancel_token: CancelToken,
    pub(crate) status_message: String,
    pub(crate) status_is_error: bool,

    // Active modal dialog & form states
    pub(crate) dialog: ActiveDialog,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) settings_scroll_reset: bool,
    pub(crate) settings_custom_open: bool,
    pub(crate) settings_hex_input: String,
    /// Snapshot of shell builtin overrides taken when the settings dialog opens
    /// or after a successful save; used for dirty detection.
    pub(crate) shell_overrides_snapshot: Vec<hyperzip_core::config::BuiltinShellItemOverride>,
    /// Verb currently being assigned to a brand-new submenu group (inline editor).
    pub(crate) shell_new_group_for: Option<String>,

    // Create Archive dialog fields
    pub(crate) comp_inputs: Vec<PathBuf>,
    pub(crate) comp_output: String,
    /// Active compress-dialog format pill (index into ui::dialogs::COMPRESS_FORMATS).
    pub(crate) comp_format_idx: usize,
    pub(crate) comp_preset: CompressionPreset,
    pub(crate) comp_codec: CodecChoice,
    pub(crate) comp_level: i32,
    pub(crate) comp_dict_mb: u32,
    pub(crate) comp_smart_store: bool,
    pub(crate) comp_solid_cluster: bool,
    pub(crate) comp_zip_mt_parallel: bool,
    pub(crate) comp_exclude: String,
    pub(crate) comp_password: String,
    pub(crate) comp_show_password: bool,
    pub(crate) comp_encrypt_headers: bool,
    pub(crate) comp_comment: String,
    pub(crate) comp_split_mb: u32,
    pub(crate) comp_recovery_pct: u8,
    pub(crate) comp_privacy_mode: bool,
    pub(crate) comp_delete_sources: bool,
    pub(crate) comp_save_to_vault: bool,

    // Hash dialog fields
    pub(crate) hash_target: String,
    pub(crate) hash_results: Vec<FileHashes>,
    pub(crate) manifest_report: Option<ManifestVerifyReport>,
    /// Algorithm used when exporting a checksum manifest (SHA-256 / BLAKE3 / CRC32).
    pub(crate) hash_export_algo: HashAlgorithm,

    // Recovery & repair dialog fields
    pub(crate) rec_target: String,
    pub(crate) rec_redundancy: u8,
    pub(crate) rec_status: String,

    // Background health dashboard (auto-runs after opening an archive)
    pub(crate) health_report: Option<HealthReport>,
    pub(crate) health_scanning: bool,
    pub(crate) health_error: Option<String>,
    pub(crate) health_seq: u64,
    pub(crate) health_cancel: CancelToken,

    // Archive diff / incremental patch dialog fields
    pub(crate) diff_base: String,
    pub(crate) diff_target: String,
    /// Per-archive passwords (empty = fall back to the session password).
    pub(crate) diff_base_password: String,
    pub(crate) diff_target_password: String,
    /// Whether entries identical on both sides are listed in the report.
    pub(crate) diff_include_identical: bool,
    pub(crate) diff_report: Option<ArchiveDiffReport>,
    pub(crate) diff_status: String,

    // DPAPI Vault fields
    pub(crate) vault_entries: Vec<VaultEntrySummary>,
    pub(crate) vault_new_label: String,
    pub(crate) vault_new_password: String,
    pub(crate) vault_show_password: bool,
    pub(crate) vault_unlocked: bool,
    /// Whether the system exposes a usable Windows Hello authenticator (probed lazily).
    pub(crate) vault_hello_available: Option<bool>,
    pub(crate) vault_hello_status: String,
    pub(crate) vault_status: String,
    pub(crate) vault_edit_id: Option<u64>,
    pub(crate) vault_edit_label: String,
    pub(crate) vault_edit_password: String,
    pub(crate) vault_edit_show: bool,

    // Pending strong confirmation for risky archive entry (RTLO / double ext / script)
    pub(crate) pending_risk_entry: Option<(usize, hyperzip_core::FileRiskReport)>,

    // Pending drop confirmation when user drags files into a read-only archive (e.g. .rar).
    // Holds the dropped file paths waiting for the user to choose repack vs. separate compress.
    pub(crate) pending_readonly_drop: Option<Vec<PathBuf>>,

    // Startup benchmark stats
    pub(crate) startup_ms: f64,

    // Compact shell context-menu quick task state
    pub(crate) quick_task: Option<QuickTaskState>,

    // Pending missing-volume relocation flow: archive path + the missing volume file name.
    pub(crate) pending_missing_volume: Option<(PathBuf, String)>,

    // Pending "ask before overwrite" extraction waiting for a conflict-policy choice.
    pub(crate) pending_conflict: Option<PendingExtractConflict>,
    pub(crate) conflict_remember: bool,

    // Generic modals (feedback / confirm / prompt).
    pub(crate) confirm_modal: Option<ConfirmState>,
    pub(crate) feedback_modal: Option<FeedbackState>,
    pub(crate) prompt_modal: Option<PromptState>,
    /// Last extraction request, kept so a security-shield block can be retried with a bypass.
    pub(crate) pending_extract_retry: Option<PendingExtractRetry>,

    // ---- Background batch task queue ----
    /// Ordered queue of compress / extract operations (running + queued + finished).
    pub(crate) queue: Vec<QueueTask>,
    /// Next monotonically increasing id assigned to an enqueued task.
    pub(crate) next_queue_id: u64,
    /// Worker-channel for queue task progress / completion messages.
    pub(crate) queue_tx: Sender<QueueWorkerMsg>,
    pub(crate) queue_rx: Receiver<QueueWorkerMsg>,
    /// True once the queue has drained and we have fired completion side-effects
    /// (Toast / shutdown). Reset when the queue is cleared.
    pub(crate) queue_shutdown_fired: bool,
    pub(crate) queue_shutdown_pending: bool,
    /// Whether the queue panel window is currently shown.
    pub(crate) queue_panel_open: bool,

    // Native window backdrop state (Mica / MicaAlt / Acrylic)
    pub(crate) applied_material: Option<(crate::ui::theme::WindowMaterial, bool)>,
    pub(crate) translucent_active: bool,
}

impl HyperZipApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        launch_action: LaunchAction,
        launch_instant: Instant,
    ) -> Self {
        let config = HyperConfig::load();
        crate::ui::fonts::configure_system_fonts(&cc.egui_ctx);
        let simd = detect_simd();
        let topo = detect_cpu_topology();
        let (tx, rx) = unbounded();
        let (queue_tx, queue_rx) = unbounded();

        let require_hello = config.require_windows_hello_for_vault;
        let vault_entries = if require_hello {
            Vec::new()
        } else {
            PasswordVault::open_default()
                .map(|v| v.list())
                .unwrap_or_default()
        };

        let mut app = Self {
            encoding: config.default_encoding,
            comp_preset: config.default_preset,
            comp_smart_store: config.smart_store_enabled,
            comp_zip_mt_parallel: true,
            comp_solid_cluster: config.solid_type_cluster,
            config,
            simd,
            topo,
            taskbar: TaskbarProgress::new(0),
            current_path: None,
            archive_info: None,
            entries: Arc::new(Vec::new()),
            entry_name_lower: Arc::new(Vec::new()),
            filtered_indices: Vec::new(),
            filter_seq: 0,
            filter_pending: false,
            filter_progress: false,
            filter_debounce_deadline: None,
            search_focus_requested: false,
            content_search_hint_at: None,
            pending_scale_confirm: None,
            selected_indices: HashSet::new(),
            last_selected_row: None,
            drag_out_guard: false,
            drag_select: DragSelectState::default(),
            search_query: String::new(),
            filter_type: EntryTypeFilter::All,
            filter_case_sensitive: false,
            filter_match_path: true,
            use_regex: false,
            show_filter_help: false,
            sort_col: SortColumn::Name,
            sort_asc: true,
            current_dir: String::new(),
            search_scope: SearchScope::Folder,
            sf_size: String::new(),
            sf_date: String::new(),
            show_search_opts: false,
            menu_advanced_open: false,
            risk_report: None,
            risk_panel_open: false,
            adv_search_open: false,
            adv: AdvSearchState::default(),
            repack_modal_open: false,
            repack_format_7z: false,
            repack_dict_mb: 32,
            session_password: String::new(),
            show_session_password: false,
            remember_session_password: true,
            password_clip_checked: false,
            password_clip_hint: String::new(),
            content_search_active: false,
            content_query: String::new(),
            content_search_hits: Vec::new(),
            content_search_done: false,
            content_search_scanned: 0,
            content_search_total: 0,
            show_preview: false,
            preview_content: None,
            preview_entry_idx: None,
            preview_mode: None,
            preview_loading: false,
            preview_seq: 0,
            tx,
            rx,
            busy: false,
            busy_label: String::new(),
            progress: None,
            cancel_token: CancelToken::new(),
            status_message: crate::ui::i18n::tr(hyperzip_core::config::Language::ZhCn, crate::ui::i18n::Msg::StatusReady).to_string(),
            status_is_error: false,
            dialog: ActiveDialog::None,
            settings_tab: SettingsTab::General,
            settings_scroll_reset: true,
            settings_custom_open: false,
            settings_hex_input: String::new(),
            shell_overrides_snapshot: Vec::new(),
            shell_new_group_for: None,
            comp_inputs: Vec::new(),
            comp_output: String::new(),
            comp_format_idx: 0,
            comp_codec: CodecChoice::Auto,
            comp_level: 9,
            comp_dict_mb: 32,
            comp_password: String::new(),
            comp_show_password: false,
            comp_encrypt_headers: false,
            comp_comment: String::new(),
            comp_exclude: String::new(),
            comp_split_mb: 0,
            comp_recovery_pct: 0,
            comp_privacy_mode: false,
            comp_delete_sources: false,
            comp_save_to_vault: false,
            hash_target: String::new(),
            hash_results: Vec::new(),
            manifest_report: None,
            hash_export_algo: HashAlgorithm::Sha256,
            rec_target: String::new(),
            rec_redundancy: 10,
            rec_status: String::new(),
            health_report: None,
            health_scanning: false,
            health_error: None,
            health_seq: 0,
            health_cancel: CancelToken::new(),
            diff_base: String::new(),
            diff_target: String::new(),
            diff_base_password: String::new(),
            diff_target_password: String::new(),
            diff_include_identical: false,
            diff_report: None,
            diff_status: String::new(),
            vault_entries,
            vault_new_label: String::new(),
            vault_new_password: String::new(),
            vault_show_password: false,
            vault_unlocked: !require_hello,
            vault_hello_available: None,
            vault_hello_status: String::new(),
            vault_status: String::new(),
            vault_edit_id: None,
            vault_edit_label: String::new(),
            vault_edit_password: String::new(),
            vault_edit_show: false,
            pending_risk_entry: None,
            pending_readonly_drop: None,
            startup_ms: launch_instant.elapsed().as_secs_f64() * 1000.0,
            quick_task: None,
            pending_missing_volume: None,
            pending_conflict: None,
            conflict_remember: false,
            confirm_modal: None,
            feedback_modal: None,
            prompt_modal: None,
            pending_extract_retry: None,
            queue: Vec::new(),
            next_queue_id: 1,
            queue_tx,
            queue_rx,
            queue_shutdown_fired: false,
            queue_shutdown_pending: false,
            queue_panel_open: false,
            applied_material: None,
            translucent_active: false,
        };

        app.apply_theme(&cc.egui_ctx);
        app.dispatch_launch_action(launch_action);

        app
    }

    fn dispatch_launch_action(&mut self, action: LaunchAction) {
        match action {
            LaunchAction::Normal
            | LaunchAction::RegisterShellSilent
            | LaunchAction::UnregisterShellSilent => {}

            LaunchAction::SmartExtract(archives) => {
                let Some(first) = archives.first().cloned() else {
                    return;
                };
                let dest = first
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                let title = if archives.len() > 1 {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BatchSmartExtract)
                        .replace("{count}", &archives.len().to_string())
                } else {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::SmartExtractLabel).to_string()
                };
                self.current_path = Some(first.clone());
                self.quick_task = Some(QuickTaskState {
                    title,
                    source_paths: archives,
                    dest_path: dest.clone(),
                    kind: QuickTaskKind::SmartExtract,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                    confirm_new_folder: None,
                });
                self.run_extract_for(first, dest, true, Vec::new());
            }

            LaunchAction::ExtractHere(archives) => {
                let Some(first) = archives.first().cloned() else {
                    return;
                };
                let dest = first
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                let suggested_folder = hyperzip_core::formats::smart_archive_stem(&first);
                let is_desktop = is_desktop_dir(&dest);
                let title = if archives.len() > 1 {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BatchExtractHere)
                        .replace("{count}", &archives.len().to_string())
                } else {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ExtractHereLabel).to_string()
                };
                self.current_path = Some(first.clone());
                self.quick_task = Some(QuickTaskState {
                    title,
                    source_paths: archives,
                    dest_path: dest,
                    kind: QuickTaskKind::ExtractHere,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                    confirm_new_folder: Some(ConfirmNewFolderState {
                        suggested_folder,
                        is_desktop,
                        scanning: true,
                        summary: None,
                    }),
                });
                self.spawn_extract_root_summary(first);
            }

            LaunchAction::ExtractToDest { archives, dest } => {
                let Some(first) = archives.first().cloned() else {
                    return;
                };
                let suggested_folder = hyperzip_core::formats::smart_archive_stem(&first);
                let is_desktop = is_desktop_dir(&dest);
                let title = if archives.len() > 1 {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BatchExtractTo)
                        .replace("{count}", &archives.len().to_string())
                } else {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ExtractToLabel).to_string()
                };
                self.current_path = Some(first.clone());
                self.quick_task = Some(QuickTaskState {
                    title,
                    source_paths: archives,
                    dest_path: dest,
                    kind: QuickTaskKind::ExtractToDest,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                    confirm_new_folder: Some(ConfirmNewFolderState {
                        suggested_folder,
                        is_desktop,
                        scanning: true,
                        summary: None,
                    }),
                });
                self.spawn_extract_root_summary(first);
            }

            LaunchAction::ExtractTo(archives) => {
                if let Some(first) = archives.into_iter().next() {
                    self.open_archive(first);
                }
            }

            LaunchAction::QuickAddZip(sources) => {
                if sources.is_empty() {
                    return;
                }
                let out = compute_unique_archive_path_for_many(&sources, "zip");
                let title = if sources.len() > 1 {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BatchQuickZip)
                        .replace("{count}", &sources.len().to_string())
                } else {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::QuickZipLabel).to_string()
                };
                self.quick_task = Some(QuickTaskState {
                    title,
                    source_paths: sources.clone(),
                    dest_path: out.clone(),
                    kind: QuickTaskKind::QuickAddZip,
                    result_path: None,
                    reveal_file: true,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                    confirm_new_folder: None,
                });
                let opts = CompressOptions {
                    preset: CompressionPreset::Fast,
                    smart_store: true,
                    solid_type_cluster: false,
                    core_mode: self.config.default_core_mode,
                    ..Default::default()
                };
                self.run_compress_with(out, sources, opts);
            }

            LaunchAction::QuickAdd7z(sources) => {
                if sources.is_empty() {
                    return;
                }
                let out = compute_unique_archive_path_for_many(&sources, "7z");
                let title = if sources.len() > 1 {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BatchQuick7z)
                        .replace("{count}", &sources.len().to_string())
                } else {
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::Quick7zLabel).to_string()
                };
                self.quick_task = Some(QuickTaskState {
                    title,
                    source_paths: sources.clone(),
                    dest_path: out.clone(),
                    kind: QuickTaskKind::QuickAdd7z,
                    result_path: None,
                    reveal_file: true,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                    confirm_new_folder: None,
                });
                let opts = CompressOptions {
                    preset: CompressionPreset::Ultra,
                    smart_store: true,
                    solid_type_cluster: true,
                    core_mode: self.config.default_core_mode,
                    ..Default::default()
                };
                self.run_compress_with(out, sources, opts);
            }

            LaunchAction::AddDialog(sources) => {
                if sources.is_empty() {
                    return;
                }
                let out = compute_unique_archive_path_for_many(&sources, "zip");
                self.comp_inputs = sources;
                self.comp_output = out.to_string_lossy().into_owned();
                self.dialog = ActiveDialog::Compress;
            }

            LaunchAction::HashFiles(paths) => {
                let files: Vec<PathBuf> = paths.iter().filter(|p| p.is_file()).cloned().collect();
                self.hash_target = paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.dialog = ActiveDialog::Hash;
                if files.is_empty() {
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HashNotFile)
                        .replace("{path}", &paths.first().map(|p| p.display().to_string()).unwrap_or_default());
                    self.status_is_error = true;
                } else {
                    self.run_hash_files(files);
                }
            }

            LaunchAction::OpenPaths(paths) => {
                // Drag-and-drop onto the exe icon: split the batch into known archives (open them)
                // and loose files/folders (compress them — the most intuitive action for users).
                let mut archives: Vec<PathBuf> = Vec::new();
                let mut loose: Vec<PathBuf> = Vec::new();
                for p in paths {
                    let is_archive =
                        p.is_file() && hyperzip_core::ArchiveFormat::detect(&p).is_some();
                    if is_archive {
                        archives.push(p);
                    } else {
                        loose.push(p);
                    }
                }

                if let Some(first_archive) = archives.first() {
                    // Open the first archive; extra archives are not auto-opened (kept simple).
                    self.open_archive(first_archive.clone());
                }

                if !loose.is_empty() {
                    let out = compute_unique_archive_path_for_many(&loose, "zip");
                    self.comp_inputs = loose;
                    self.comp_output = out.to_string_lossy().into_owned();
                    if archives.is_empty() {
                        self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DroppedOpenedCompress).to_string();
                        self.status_is_error = false;
                    }
                    self.dialog = ActiveDialog::Compress;
                }
            }
        }
    }

    pub(crate) fn vault_auto_try(&self) -> bool {
        self.config.auto_try_vault
            && (!self.config.require_windows_hello_for_vault || self.vault_unlocked)
    }

    pub(crate) fn apply_require_windows_hello(&mut self, enable: bool) -> bool {
        if enable == self.config.require_windows_hello_for_vault {
            return true;
        }
        if !enable
            && self.config.require_windows_hello_for_vault
            && PasswordVault::verify_with_windows_hello(
                crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HelloClosePrompt),
            )
            .is_err()
        {
            let msg = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HelloCloseFailed).to_string();
            self.vault_hello_status = msg.clone();
            self.status_message = msg;
            self.status_is_error = true;
            return false;
        }
        self.config.require_windows_hello_for_vault = enable;
        if enable {
            self.vault_unlocked = false;
            self.vault_entries.clear();
        } else {
            self.vault_unlocked = true;
            self.vault_entries = PasswordVault::open_default()
                .map(|v| v.list())
                .unwrap_or_default();
        }
        self.vault_hello_status.clear();
        let _ = self.config.save();
        true
    }

    pub(crate) fn is_dark(&self) -> bool {
        match self.config.theme {
            ThemeMode::System => is_system_dark_mode(),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        }
    }

    pub(crate) fn apply_theme(&mut self, ctx: &Context) {
        crate::ui::theme::apply_theme(
            ctx,
            &self.config,
            self.is_dark(),
            self.translucent_active,
        );
    }

    fn sync_window_material(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let dark = self.is_dark();
        let material = crate::ui::theme::effective_material(&self.config);
        if self.applied_material == Some((material, dark)) {
            return;
        }
        self.applied_material = Some((material, dark));
        let active = crate::ui::theme::apply_window_material(frame, material, dark);
        let translucent = active && material != crate::ui::theme::WindowMaterial::None;
        if self.translucent_active != translucent {
            self.translucent_active = translucent;
            self.apply_theme(ctx);
        }
    }
}

impl eframe::App for HyperZipApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.translucent_active {
            // Native Mica / Acrylic shows through: panels paint their own tinted layers.
            [0.0, 0.0, 0.0, 0.0]
        } else {
            crate::ui::theme::palette(&self.config, self.is_dark(), false)
                .bg
                .to_normalized_gamma_f32()
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.sync_window_material(ctx, frame);
        self.poll_worker_messages(ctx);
        self.poll_queue_messages();

        // Debounced search input: dispatch the background filter/sort once typing settles.
        if let Some(deadline) = self.filter_debounce_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.filter_debounce_deadline = None;
                self.rebuild_filter_and_sort();
            } else {
                ctx.request_repaint_after(deadline - now);
            }
        }
        if let Some(at) = self.content_search_hint_at {
            let elapsed = at.elapsed();
            if elapsed >= std::time::Duration::from_millis(2500) {
                self.content_search_hint_at = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(2500) - elapsed);
            }
        }

        // Keep the UI repainting while any queue task is running so progress bars stay live.
        let queue_busy = self.queue.iter().any(|t| t.state == QueueTaskState::Running);
        if queue_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }

        // Sync UI scaling (persisted in hyperzip.json) + Ctrl +/-/0 shortcuts
        let mut scale = self.config.ui_scale.clamp(0.75, 1.75);
        let mut scale_changed = false;
        ctx.input(|i| {
            if i.modifiers.ctrl {
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    scale = (scale + 0.1).min(1.75);
                    scale_changed = true;
                } else if i.key_pressed(Key::Minus) {
                    scale = (scale - 0.1).max(0.75);
                    scale_changed = true;
                } else if i.key_pressed(Key::Num0) {
                    scale = 1.0;
                    scale_changed = true;
                }
            }
        });
        if scale_changed {
            self.config.ui_scale = (scale * 20.0).round() / 20.0;
            // 快捷键缩放即时生效，视为已确认，取消待确认的倒计时恢复。
            self.pending_scale_confirm = None;
            let _ = self.config.save();
        }
        if (ctx.zoom_factor() - self.config.ui_scale.clamp(0.75, 1.75)).abs() > 0.005 {
            ctx.set_zoom_factor(self.config.ui_scale.clamp(0.75, 1.75));
        }

        // Compact progress window for Windows Explorer right-click quick actions
        if self.quick_task.is_some() {
            self.render_quick_task_ui(ctx);
            return;
        }

        self.handle_dropped_files(ctx);

        if self.drag_out_guard && !ctx.input(|i| i.pointer.any_down()) {
            self.drag_out_guard = false;
        }

        if self.busy || self.health_scanning || self.filter_pending || self.preview_loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        if !self.busy
            && self.quick_task.is_none()
            && !ctx.wants_keyboard_input()
        {
            let (ctrl_c, ctrl_v, ctrl_a, ctrl_f, ctrl_shift_f, ctrl_k) = ctx.input(|i| {
                let plain_ctrl = i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt;
                (
                    plain_ctrl && i.key_pressed(Key::C),
                    plain_ctrl && i.key_pressed(Key::V),
                    plain_ctrl && i.key_pressed(Key::A),
                    plain_ctrl && i.key_pressed(Key::F),
                    i.modifiers.ctrl && i.modifiers.shift && !i.modifiers.alt && i.key_pressed(Key::F),
                    plain_ctrl && i.key_pressed(Key::K),
                )
            });
            if ctrl_a
                && !self.show_preview
                && self.dialog == ActiveDialog::None
                && self.current_path.is_some()
                && !self.filtered_indices.is_empty()
            {
                self.selected_indices = self.filtered_indices.iter().copied().collect();
                self.last_selected_row = self.filtered_indices.first().copied();
            }
            if ctrl_c
                && !self.show_preview
                && self.dialog == ActiveDialog::None
                && self.current_path.is_some()
                && !self.selected_indices.is_empty()
            {
                self.copy_selected_to_clipboard();
            }
            if ctrl_v
                && !self.show_preview
                && matches!(self.dialog, ActiveDialog::None | ActiveDialog::Compress)
            {
                self.paste_clipboard_files();
            }
            // Phase 3.2: Ctrl+F / Ctrl+Shift+F / Ctrl+K — search scope shortcuts.
            if self.dialog == ActiveDialog::None {
                if ctrl_f {
                    self.search_scope = SearchScope::Folder;
                    self.search_focus_requested = true;
                } else if ctrl_shift_f {
                    self.search_scope = SearchScope::Subfolders;
                    self.search_focus_requested = true;
                } else if ctrl_k {
                    self.search_scope = SearchScope::Archive;
                    self.search_focus_requested = true;
                }
            }
        }

        // Spacebar instant preview shortcut (PRD Section 4.4.2)
        self.render_main_ui(ctx);
    }
}

pub(crate) fn clipboard_read_password() -> Option<String> {
    let mut board = arboard::Clipboard::new().ok()?;
    let text = board.get_text().ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn clipboard_write_secret(text: &str) -> Result<(), String> {
    let mut board = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    board.set_text(text.to_string()).map_err(|e| e.to_string())
}

pub(crate) fn looks_like_password(text: &str) -> bool {
    let len = text.chars().count();
    if len == 0 || len > 128 || text.contains('\n') {
        return false;
    }
    let mut prev_ws = false;
    for ch in text.chars() {
        let ws = ch.is_whitespace();
        if ws && prev_ws {
            return false;
        }
        prev_ws = ws;
    }
    true
}

pub(crate) fn preview_clip(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 12 {
        text.to_string()
    } else {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 2..].iter().collect();
        format!("{head}***{tail}")
    }
}
