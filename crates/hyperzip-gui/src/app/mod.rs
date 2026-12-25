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

pub(crate) use crate::ui::preview::{
    build_preview, PreviewContent, PreviewMode, MAX_PREVIEW_BYTES,
};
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
pub(crate) use hyperzip_win::cpu::{
    detect_cpu_topology, detect_simd, CoreMode, CpuTopology, SimdCapabilities,
};
pub(crate) use hyperzip_win::drag_drop::{start_virtual_file_drag, VirtualDragItem};
pub(crate) use hyperzip_win::taskbar::{TaskbarProgress, TaskbarState};
pub(crate) use hyperzip_win::theme::is_system_dark_mode;
pub(crate) use std::collections::HashSet;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::Arc;
pub(crate) use std::time::Instant;

pub(crate) use crate::filter::{CompiledFilter, EntryTypeFilter, FilterOptions};

mod appearance;
mod clipboard;
mod helpers;
mod launch;
mod lifecycle;
pub(crate) mod queue;
mod state;
mod vault;
mod worker;

pub(crate) use clipboard::{
    clipboard_read_password, clipboard_write_secret, looks_like_password, preview_clip,
};
pub(crate) use launch::is_desktop_dir;
pub use launch::LaunchAction;
pub(crate) use state::*;
pub(crate) use worker::{ratio_percent, short_name};

pub(crate) use helpers::{
    compute_unique_archive_path, compute_unique_archive_path_for_many, fmt_bytes, open_in_explorer,
};
pub(crate) use queue::{QueueOp, QueueTask, QueueTaskState, QueueWorkerMsg};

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
    /// Folder to re-enter once the next archive load finishes (after in-archive modify).
    pub(crate) dir_restore: Option<String>,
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
    pub(crate) batch_convert_modal: Option<BatchConvertDialogState>,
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
    /// Filter text for the archive-extension list in the "文件关联" settings tab.
    pub(crate) assoc_search: String,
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
    /// Minimal quick-hash dialog state (opened from the health strip).
    pub(crate) qh_algo: HashAlgorithm,
    pub(crate) qh_running: bool,
    pub(crate) qh_result: Option<String>,
    pub(crate) qh_error: Option<String>,
    /// SM2 + SM3 signature/verification state inside the Hash dialog.
    pub(crate) sm2_secret_key: String,
    pub(crate) sm2_public_key: String,
    pub(crate) sm2_dist_id: String,
    pub(crate) sm2_sig_path: String,
    pub(crate) sm2_status: Option<(bool, String)>,

    // Recovery & repair dialog fields
    pub(crate) rec_target: String,
    pub(crate) rec_redundancy: u8,
    pub(crate) rec_status: String,

    // Background health dashboard (auto-runs after opening an archive)
    pub(crate) health_report: Option<HealthReport>,
    pub(crate) health_scanning: bool,
    /// Set when the user cancelled the running scan (shows "已停止校验").
    pub(crate) health_stopped: bool,
    /// Entries verified so far / scheduled total for the running scan.
    pub(crate) health_progress: Option<(usize, usize)>,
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
