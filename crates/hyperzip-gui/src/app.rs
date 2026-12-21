//! HyperZip V2.0 Native GPU-Accelerated Desktop Application (`egui` / `eframe`).
//!
//! Features:
//! - Million-entry virtual scrolling table (`TableBuilder::body().rows(...)`)
//! - Live substring & regex filtering + sorting + directory navigation
//! - Instant Spacebar / double-click preview (code syntax highlighting, JSON/XML, Markdown, Images, Hex)
//! - Native Windows virtual file stream drag-and-drop (`IDataObject` + `DoDragDrop`)
//! - Windows `ITaskbarList3` progress bar sync & dark/light theme adaptation
//! - Full dialogs: Create Archive (4 presets, codecs, Smart Store, AES-256, Split Volumes, RS Recovery),
//!   Hash Verifier (BLAKE3/SHA-256/CRC32 + manifest), Recovery/Repair, DPAPI Password Vault,
//!   Settings & Win11 Shell Integration, 1M-Entry Virtual List Benchmark Mode.

use crate::preview::{build_preview, render_preview, PreviewContent, MAX_PREVIEW_BYTES};
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{Color32, Context, Key, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use hyperzip_core::config::{is_portable_mode, HyperConfig, ThemeMode};
use hyperzip_core::encoding::{redecode_entries, EncodingChoice};
use hyperzip_core::hash::{self, FileHashes, HashAlgorithm, ManifestVerifyReport};
use hyperzip_core::recovery::{self, RecoveryCreateReport, RecoveryRepairReport, RecoveryVerifyReport};
use hyperzip_core::split::VolumePreset;
use hyperzip_core::types::{
    ArchiveEntry, ArchiveInfo, CancelToken, CodecChoice, CompressOptions, CompressionPreset,
    ExtractOptions, FaultPolicy, ProgressCallback, ProgressEvent, RepairReport, TestReport,
};
use hyperzip_core::vault::{PasswordVault, VaultEntrySummary};
use hyperzip_core::HyperEngine;
use hyperzip_win::cpu::{detect_cpu_topology, detect_simd, CoreMode, CpuTopology, SimdCapabilities};
use hyperzip_win::drag_drop::{start_virtual_file_drag, VirtualDragItem};
use hyperzip_win::taskbar::{TaskbarProgress, TaskbarState};
use hyperzip_win::theme::is_system_dark_mode;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Launch action parsed from command-line arguments (including Windows Explorer context menu verbs).
#[derive(Debug, Clone)]
pub enum LaunchAction {
    Normal,
    RegisterShellSilent,
    UnregisterShellSilent,
    SmartExtract(PathBuf),
    ExtractHere(PathBuf),
    ExtractTo(PathBuf),
    ExtractToDest { archive: PathBuf, dest: PathBuf },
    QuickAddZip(Vec<PathBuf>),
    QuickAdd7z(Vec<PathBuf>),
    AddDialog(Vec<PathBuf>),
    HashFile(PathBuf),
    OpenPath(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuickTaskKind {
    SmartExtract,
    ExtractHere,
    ExtractToDest,
    QuickAddZip,
    QuickAdd7z,
}

struct QuickTaskState {
    title: String,
    source_paths: Vec<PathBuf>,
    dest_path: PathBuf,
    kind: QuickTaskKind,
    result_path: Option<PathBuf>,
    reveal_file: bool,
    completed_at: Option<Instant>,
    auto_close: bool,
    password_needed: bool,
}

enum WorkerMsg {
    Progress(ProgressEvent),
    ArchiveLoaded {
        info: ArchiveInfo,
        entries: Vec<ArchiveEntry>,
    },
    OperationDone {
        message: String,
        result_path: Option<PathBuf>,
        reveal_file: bool,
    },
    TestDone(TestReport),
    RepairDone(RepairReport),
    HashDone(FileHashes),
    ManifestDone(ManifestVerifyReport),
    RecoveryCreateDone(RecoveryCreateReport),
    RecoveryVerifyDone(RecoveryVerifyReport),
    RecoveryRepairDone(RecoveryRepairReport),
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveDialog {
    None,
    Compress,
    Hash,
    Recovery,
    Vault,
    Settings,
    PasswordPrompt,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    Name,
    Size,
    Packed,
    Method,
}

pub struct HyperZipApp {
    config: HyperConfig,
    simd: SimdCapabilities,
    topo: CpuTopology,
    portable: bool,
    taskbar: TaskbarProgress,

    // Current archive state
    current_path: Option<PathBuf>,
    archive_info: Option<ArchiveInfo>,
    entries: Vec<ArchiveEntry>,
    filtered_indices: Vec<usize>,
    selected_indices: HashSet<usize>,
    last_selected_row: Option<usize>,

    // Search, sorting & encoding
    search_query: String,
    use_regex: bool,
    sort_col: SortColumn,
    sort_asc: bool,
    encoding: EncodingChoice,
    session_password: String,

    // Preview panel
    show_preview: bool,
    preview_content: Option<PreviewContent>,

    // Background task & progress
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    busy: bool,
    busy_label: String,
    progress: Option<ProgressEvent>,
    cancel_token: CancelToken,
    status_message: String,
    status_is_error: bool,

    // Active modal dialog & form states
    dialog: ActiveDialog,

    // Create Archive dialog fields
    comp_inputs: Vec<PathBuf>,
    comp_output: String,
    comp_preset: CompressionPreset,
    comp_codec: CodecChoice,
    comp_level: i32,
    comp_dict_mb: u32,
    comp_smart_store: bool,
    comp_solid_cluster: bool,
    comp_password: String,
    comp_encrypt_headers: bool,
    comp_comment: String,
    comp_split_idx: usize,
    comp_recovery_pct: u8,

    // Hash dialog fields
    hash_target: String,
    hash_result: Option<FileHashes>,
    manifest_report: Option<ManifestVerifyReport>,

    // Recovery & repair dialog fields
    rec_target: String,
    rec_redundancy: u8,
    rec_status: String,

    // DPAPI Vault fields
    vault_entries: Vec<VaultEntrySummary>,
    vault_new_label: String,
    vault_new_password: String,

    // Test report banner
    last_test_report: Option<TestReport>,

    // Startup benchmark stats
    startup_ms: f64,

    // Compact shell context-menu quick task state
    quick_task: Option<QuickTaskState>,
}

impl HyperZipApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        launch_action: LaunchAction,
        launch_instant: Instant,
    ) -> Self {
        crate::fonts::configure_system_fonts(&cc.egui_ctx);

        let config = HyperConfig::load();
        let simd = detect_simd();
        let topo = detect_cpu_topology();
        let portable = is_portable_mode();
        let (tx, rx) = unbounded();

        let vault_entries = PasswordVault::open_default()
            .map(|v| v.list())
            .unwrap_or_default();

        let mut app = Self {
            encoding: config.default_encoding,
            comp_preset: config.default_preset,
            comp_smart_store: config.smart_store_enabled,
            comp_solid_cluster: config.solid_type_cluster,
            config,
            simd,
            topo,
            portable,
            taskbar: TaskbarProgress::new(0),
            current_path: None,
            archive_info: None,
            entries: Vec::new(),
            filtered_indices: Vec::new(),
            selected_indices: HashSet::new(),
            last_selected_row: None,
            search_query: String::new(),
            use_regex: false,
            sort_col: SortColumn::Name,
            sort_asc: true,
            session_password: String::new(),
            show_preview: false,
            preview_content: None,
            tx,
            rx,
            busy: false,
            busy_label: String::new(),
            progress: None,
            cancel_token: CancelToken::new(),
            status_message: "就绪 — 拖放压缩包打开，或点击“新建压缩”开始".to_string(),
            status_is_error: false,
            dialog: ActiveDialog::None,
            comp_inputs: Vec::new(),
            comp_output: String::new(),
            comp_codec: CodecChoice::Auto,
            comp_level: 9,
            comp_dict_mb: 32,
            comp_password: String::new(),
            comp_encrypt_headers: false,
            comp_comment: String::new(),
            comp_split_idx: 0,
            comp_recovery_pct: 0,
            hash_target: String::new(),
            hash_result: None,
            manifest_report: None,
            rec_target: String::new(),
            rec_redundancy: 10,
            rec_status: String::new(),
            vault_entries,
            vault_new_label: String::new(),
            vault_new_password: String::new(),
            last_test_report: None,
            startup_ms: launch_instant.elapsed().as_secs_f64() * 1000.0,
            quick_task: None,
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

            LaunchAction::SmartExtract(archive) => {
                let dest = archive
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                self.current_path = Some(archive.clone());
                self.quick_task = Some(QuickTaskState {
                    title: "✨ 智能解压 (Smart Extract)".to_string(),
                    source_paths: vec![archive.clone()],
                    dest_path: dest.clone(),
                    kind: QuickTaskKind::SmartExtract,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                });
                self.run_extract_for(archive, dest, true, Vec::new());
            }

            LaunchAction::ExtractHere(archive) => {
                let dest = archive
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                self.current_path = Some(archive.clone());
                self.quick_task = Some(QuickTaskState {
                    title: "📤 解压到当前文件夹".to_string(),
                    source_paths: vec![archive.clone()],
                    dest_path: dest.clone(),
                    kind: QuickTaskKind::ExtractHere,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                });
                self.run_extract_for(archive, dest, false, Vec::new());
            }

            LaunchAction::ExtractToDest { archive, dest } => {
                self.current_path = Some(archive.clone());
                self.quick_task = Some(QuickTaskState {
                    title: "📤 解压到指定文件夹".to_string(),
                    source_paths: vec![archive.clone()],
                    dest_path: dest.clone(),
                    kind: QuickTaskKind::ExtractToDest,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                });
                self.run_extract_for(archive, dest, false, Vec::new());
            }

            LaunchAction::ExtractTo(archive) => {
                self.open_archive(archive);
            }

            LaunchAction::QuickAddZip(sources) => {
                if sources.is_empty() {
                    return;
                }
                let out = compute_unique_archive_path_for_many(&sources, "zip");
                let title = if sources.len() > 1 {
                    format!("📦 快速合并压缩 {} 项为 .zip (Smart Store)", sources.len())
                } else {
                    "📦 快速压缩为 .zip (Smart Store)".to_string()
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
                    format!("🗜 极限合并压缩 {} 项为 .7z (Ultra)", sources.len())
                } else {
                    "🗜 极限压缩为 .7z (Ultra)".to_string()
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

            LaunchAction::HashFile(p) => {
                self.hash_target = p.to_string_lossy().into_owned();
                self.dialog = ActiveDialog::Hash;
                if p.is_file() {
                    self.run_hash_file(p);
                } else {
                    self.status_message =
                        format!("所选路径不是普通文件，请选择具体文件进行哈希校验: {}", p.display());
                    self.status_is_error = true;
                }
            }

            LaunchAction::OpenPath(p) => {
                if p.is_file() && hyperzip_core::ArchiveFormat::detect(&p).is_some() {
                    self.open_archive(p);
                } else {
                    let out = compute_unique_archive_path(&p, "zip");
                    self.status_message = format!(
                        "该路径不是已知归档格式，已为您打开新建压缩对话框: {}",
                        p.display()
                    );
                    self.status_is_error = false;
                    self.comp_inputs = vec![p];
                    self.comp_output = out.to_string_lossy().into_owned();
                    self.dialog = ActiveDialog::Compress;
                }
            }
        }
    }

    fn is_dark(&self) -> bool {
        match self.config.theme {
            ThemeMode::System => is_system_dark_mode(),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        }
    }

    fn apply_theme(&self, ctx: &Context) {
        if self.is_dark() {
            ctx.set_visuals(egui::Visuals::dark());
        } else {
            ctx.set_visuals(egui::Visuals::light());
        }
    }

    fn open_archive(&mut self, path: PathBuf) {
        self.current_path = Some(path.clone());
        self.rec_target = path.to_string_lossy().into_owned();
        self.hash_target = path.to_string_lossy().into_owned();
        self.config.record_recent(&path);
        let _ = self.config.save();

        self.busy = true;
        self.busy_label = format!("正在打开 {} ...", path.display());
        self.taskbar.set_state(TaskbarState::Indeterminate);

        let tx = self.tx.clone();
        let enc = self.encoding;
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.config.auto_try_vault;

        std::thread::spawn(move || {
            match HyperEngine::list(&path, enc, pwd.as_deref(), use_vault) {
                Ok((info, entries)) => {
                    let _ = tx.send(WorkerMsg::ArchiveLoaded { info, entries });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    fn rebuild_filter_and_sort(&mut self) {
        let q = self.search_query.trim();
        self.filtered_indices.clear();

        if q.is_empty() {
            self.filtered_indices.extend(0..self.entries.len());
        } else if self.use_regex {
            if let Ok(re) = regex::Regex::new(q) {
                for (i, e) in self.entries.iter().enumerate() {
                    if re.is_match(&e.path) {
                        self.filtered_indices.push(i);
                    }
                }
            }
        } else {
            let lower = q.to_ascii_lowercase();
            for (i, e) in self.entries.iter().enumerate() {
                if e.path.to_ascii_lowercase().contains(&lower) {
                    self.filtered_indices.push(i);
                }
            }
        }

        // Skip expensive full sort when virtual list has > 250k items unless user explicitly re-sorts
        if self.filtered_indices.len() <= 250_000 {
            let entries = &self.entries;
            let col = self.sort_col;
            let asc = self.sort_asc;
            self.filtered_indices.sort_unstable_by(|&a, &b| {
                let ea = &entries[a];
                let eb = &entries[b];
                let ord = match col {
                    SortColumn::Name => eb.is_dir.cmp(&ea.is_dir).then_with(|| ea.path.cmp(&eb.path)),
                    SortColumn::Size => ea.size.cmp(&eb.size),
                    SortColumn::Packed => ea.compressed_size.cmp(&eb.compressed_size),
                    SortColumn::Method => ea.method.cmp(&eb.method),
                };
                if asc {
                    ord
                } else {
                    ord.reverse()
                }
            });
        }
    }

    fn run_extract(&mut self, dest: PathBuf, smart: bool, only_selected: bool) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };

        let selected_entries = if only_selected && !self.selected_indices.is_empty() {
            self.selected_indices
                .iter()
                .filter_map(|&idx| self.entries.get(idx).map(|e| e.path.clone()))
                .collect()
        } else {
            Vec::new()
        };

        self.run_extract_for(archive_path, dest, smart, selected_entries);
    }

    fn run_extract_for(
        &mut self,
        archive_path: PathBuf,
        dest: PathBuf,
        smart: bool,
        selected_entries: Vec<String>,
    ) {
        let opts = ExtractOptions {
            smart_extract: smart,
            overwrite: true,
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.config.auto_try_vault,
            encoding: self.encoding,
            fault_policy: FaultPolicy::SkipCorrupt,
            security: self.config.security.clone(),
            selected_entries,
            threads: None,
            core_mode: self.config.default_core_mode,
        };

        self.busy = true;
        self.status_is_error = false;
        self.busy_label = format!("正在解压至 {} ...", dest.display());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::extract(&archive_path, &dest, &opts, &cancel, Some(&cb)) {
                Ok(rep) => {
                    let out_dir = rep.output_dir.clone();
                    let msg = format!(
                        "解压完成: {} 个文件, {} 个文件夹 ({}) -> {} (耗时 {} ms{})",
                        rep.extracted_files,
                        rep.extracted_dirs,
                        fmt_bytes(rep.total_bytes),
                        out_dir.display(),
                        rep.elapsed_ms,
                        if rep.smart_subfolder_created {
                            ", 智能创建同名目录"
                        } else {
                            ""
                        }
                    );
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: msg,
                        result_path: Some(out_dir),
                        reveal_file: false,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    fn run_compress(&mut self) {
        if self.comp_inputs.is_empty() || self.comp_output.trim().is_empty() {
            self.status_message = "请选择输入文件和输出压缩包路径".to_string();
            self.status_is_error = true;
            return;
        }
        let split_volume_size = match self.comp_split_idx {
            1 => Some(VolumePreset::Mb100.bytes()),
            2 => Some(VolumePreset::Mb500.bytes()),
            3 => Some(VolumePreset::Gb2.bytes()),
            4 => Some(VolumePreset::Gb4.bytes()),
            5 => Some(VolumePreset::Fat32.bytes()),
            _ => None,
        };

        let opts = CompressOptions {
            format: None,
            preset: self.comp_preset,
            codec: self.comp_codec,
            level: Some(self.comp_level),
            dict_size_mb: Some(self.comp_dict_mb),
            block_size_mb: Some(16),
            smart_store: self.comp_smart_store,
            solid_type_cluster: self.comp_solid_cluster,
            password: if self.comp_password.is_empty() {
                None
            } else {
                Some(self.comp_password.clone())
            },
            encrypt_headers: self.comp_encrypt_headers,
            comment: if self.comp_comment.is_empty() {
                None
            } else {
                Some(self.comp_comment.clone())
            },
            split_volume_size,
            recovery_percent: if self.comp_recovery_pct > 0 {
                Some(self.comp_recovery_pct)
            } else {
                None
            },
            threads: None,
            core_mode: self.config.default_core_mode,
        };

        let out_path = PathBuf::from(self.comp_output.trim());
        let inputs = self.comp_inputs.clone();
        self.dialog = ActiveDialog::None;
        self.run_compress_with(out_path, inputs, opts);
    }

    fn run_compress_with(
        &mut self,
        out_path: PathBuf,
        inputs: Vec<PathBuf>,
        opts: CompressOptions,
    ) {
        self.busy = true;
        self.status_is_error = false;
        self.busy_label = format!("正在创建压缩包 {} ...", out_path.display());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::compress(&out_path, &inputs, &opts, &cancel, Some(&cb)) {
                Ok(rep) => {
                    let result_file = rep
                        .volumes
                        .first()
                        .cloned()
                        .unwrap_or_else(|| rep.output_path.clone());
                    let msg = format!(
                        "压缩完成: {} ({} -> {}, {} 卷, 耗时 {} ms)",
                        rep.output_path.display(),
                        fmt_bytes(rep.total_input_bytes),
                        fmt_bytes(rep.archive_bytes),
                        rep.volumes.len(),
                        rep.elapsed_ms
                    );
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: msg,
                        result_path: Some(result_file),
                        reveal_file: true,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    fn run_test(&mut self) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let opts = ExtractOptions {
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.config.auto_try_vault,
            encoding: self.encoding,
            security: self.config.security.clone(),
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };
        self.busy = true;
        self.busy_label = "正在校验归档完整性与安全策略...".to_string();
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(move || match HyperEngine::test(&archive_path, &opts, &cancel) {
            Ok(rep) => {
                let _ = tx.send(WorkerMsg::TestDone(rep));
            }
            Err(e) => {
                let _ = tx.send(WorkerMsg::Error(e.to_string()));
            }
        });
    }

    fn run_hash_file(&mut self, target: PathBuf) {
        self.busy = true;
        self.busy_label = format!("正在计算哈希 (BLAKE3/SHA-256/CRC32): {}", target.display());
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(move || match hash::compute_file_hashes(&target, Some(&cancel)) {
            Ok(h) => {
                let _ = tx.send(WorkerMsg::HashDone(h));
            }
            Err(e) => {
                let _ = tx.send(WorkerMsg::Error(e.to_string()));
            }
        });
    }

    fn preview_entry(&mut self, ctx: &Context, entry_idx: usize) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let Some(entry) = self.entries.get(entry_idx).cloned() else {
            return;
        };
        if entry.is_dir {
            return;
        }
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.as_str())
        };
        match HyperEngine::read_entry_bytes(
            &archive_path,
            &entry,
            self.encoding,
            pwd,
            self.config.auto_try_vault,
            MAX_PREVIEW_BYTES,
        ) {
            Ok(bytes) => {
                self.preview_content = Some(build_preview(ctx, &entry.path, &bytes, entry.size));
                self.show_preview = true;
            }
            Err(e) => {
                self.preview_content = Some(PreviewContent::Error(e.to_string()));
                self.show_preview = true;
            }
        }
    }

    fn trigger_virtual_drag_out(&mut self) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let selected: Vec<ArchiveEntry> = self
            .selected_indices
            .iter()
            .filter_map(|&idx| self.entries.get(idx).cloned())
            .collect();
        if selected.is_empty() {
            return;
        }
        let drag_items: Vec<VirtualDragItem> = selected
            .iter()
            .map(|e| VirtualDragItem {
                relative_path: e.path.clone(),
                size: e.size,
                is_dir: e.is_dir,
            })
            .collect();
        let enc = self.encoding;
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.config.auto_try_vault;

        let provider = Arc::new(move |idx: usize| -> Result<Vec<u8>, String> {
            let entry = selected
                .get(idx)
                .ok_or_else(|| "Index out of range".to_string())?;
            HyperEngine::read_entry_bytes(
                &archive_path,
                entry,
                enc,
                pwd.as_deref(),
                use_vault,
                512 * 1024 * 1024,
            )
            .map_err(|e| e.to_string())
        });

        match start_virtual_file_drag(drag_items, provider) {
            Ok(true) => {
                self.status_message = "虚拟文件流拖拽输出完成 (IDataObject/IStream)".to_string();
                self.status_is_error = false;
            }
            Ok(false) => {
                self.status_message = "虚拟拖拽已取消".to_string();
                self.status_is_error = false;
            }
            Err(e) => {
                self.status_message = format!("虚拟拖拽失败: {e}");
                self.status_is_error = true;
            }
        }
    }

    /// Generate 1,000,000 virtual entries in memory to demonstrate 60 FPS virtual scrolling (PRD 4.4.2).
    fn load_million_entry_demo(&mut self) {
        let t0 = Instant::now();
        let count = 1_000_000usize;
        let mut list = Vec::with_capacity(count);
        for i in 0..count {
            list.push(ArchiveEntry {
                index: i,
                path: format!("virtual_1m/dir_{:03}/file_{:07}.rs", i / 1000, i),
                raw_name: Vec::new(),
                is_dir: false,
                is_symlink: false,
                symlink_target: None,
                size: 4096,
                compressed_size: 1024,
                modified: Some("2026-12-20 12:00:00".to_string()),
                crc32: Some(i as u32),
                encrypted: false,
                method: "Zstd".to_string(),
                comment: None,
            });
        }
        self.current_path = None;
        self.archive_info = Some(ArchiveInfo {
            path: PathBuf::from("<1,000,000 Virtual Entries Stress Test>"),
            format: hyperzip_core::ArchiveFormat::Zip,
            archive_size: 1_024_000_000,
            entry_count: count,
            total_uncompressed: 4_096_000_000,
            total_compressed: 1_024_000_000,
            has_encrypted_entries: false,
            comment: Some("100 万级虚拟滚动性能演示".to_string()),
            detected_encoding: "UTF-8".to_string(),
            is_split: false,
            volume_count: 1,
            has_recovery_record: false,
        });
        self.entries = list;
        self.selected_indices.clear();
        self.rebuild_filter_and_sort();
        self.status_message = format!(
            "已加载 1,000,000 条虚拟文件条目（耗时 {} ms）— 畅享 60 FPS 虚拟滚动与毫秒筛选！",
            t0.elapsed().as_millis()
        );
        self.status_is_error = false;
    }

    fn poll_worker_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::Progress(ev) => {
                    self.taskbar
                        .set_progress(ev.processed_bytes, ev.total_bytes.max(1));
                    self.progress = Some(ev);
                }
                WorkerMsg::ArchiveLoaded { info, entries } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = format!(
                        "已打开 {} [{}] — {} 个条目，编码 {}",
                        info.path.display(),
                        info.format.display_name(),
                        entries.len(),
                        info.detected_encoding
                    );
                    self.status_is_error = false;
                    self.archive_info = Some(info);
                    self.entries = entries;
                    self.selected_indices.clear();
                    self.last_test_report = None;
                    self.rebuild_filter_and_sort();
                }
                WorkerMsg::OperationDone {
                    message,
                    result_path,
                    reveal_file,
                } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = message;
                    self.status_is_error = false;
                    if let Some(ref mut qt) = self.quick_task {
                        qt.result_path = result_path;
                        qt.reveal_file = reveal_file;
                        qt.completed_at = Some(Instant::now());
                        qt.password_needed = false;
                    }
                }
                WorkerMsg::TestDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(if rep.ok {
                        TaskbarState::NoProgress
                    } else {
                        TaskbarState::Error
                    });
                    self.status_message = if rep.ok {
                        format!(
                            "完整性与安全检测通过：已校验 {} 个条目 (耗时 {} ms)",
                            rep.checked_entries, rep.elapsed_ms
                        )
                    } else {
                        format!(
                            "检测到异常：{} 项损坏，{} 项安全告警",
                            rep.corrupted_entries.len(),
                            rep.security_alerts.len()
                        )
                    };
                    self.status_is_error = !rep.ok;
                    self.last_test_report = Some(rep);
                }
                WorkerMsg::RepairDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status = format!(
                        "修复完成 (耗时 {} ms)：恢复 {} 项 ({})，使用恢复记录={}",
                        rep.elapsed_ms,
                        rep.recovered_entries,
                        fmt_bytes(rep.total_recovered_bytes),
                        rep.used_recovery_record
                    );
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                }
                WorkerMsg::HashDone(h) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.hash_result = Some(h);
                    self.status_message = "哈希计算完成".to_string();
                    self.status_is_error = false;
                }
                WorkerMsg::ManifestDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = format!(
                        "清单校验完成：{} 通过，{} 失败",
                        rep.passed, rep.failed
                    );
                    self.status_is_error = rep.failed > 0;
                    self.manifest_report = Some(rep);
                }
                WorkerMsg::RecoveryCreateDone(rep) => {
                    self.busy = false;
                    self.rec_status = format!(
                        "已生成恢复记录 {} ({}% 冗余, {} 条带)",
                        rep.recovery_path.display(),
                        rep.redundancy_percent,
                        rep.stripe_count
                    );
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                }
                WorkerMsg::RecoveryVerifyDone(rep) => {
                    self.busy = false;
                    self.rec_status = format!(
                        "恢复记录校验：完好={} | 可修复={} | 损坏数据片={} | 损坏校验片={}",
                        rep.intact,
                        rep.repairable,
                        rep.damaged_data_shards,
                        rep.damaged_parity_shards
                    );
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = !rep.intact;
                }
                WorkerMsg::RecoveryRepairDone(rep) => {
                    self.busy = false;
                    self.rec_status = format!(
                        "Reed-Solomon 修复成功：重建 {} 个损坏分片，BLAKE3 校验通过={}",
                        rep.repaired_shards, rep.verified_blake3_ok
                    );
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                }
                WorkerMsg::Error(err) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::Error);
                    let is_pwd_err = err.to_ascii_lowercase().contains("password");
                    if let Some(ref mut qt) = self.quick_task {
                        qt.auto_close = false;
                        qt.completed_at = None;
                        if is_pwd_err {
                            qt.password_needed = true;
                        }
                    } else if is_pwd_err {
                        self.dialog = ActiveDialog::PasswordPrompt;
                    }
                    self.status_message = format!("错误: {err}");
                    self.status_is_error = true;
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        if dropped.len() == 1 && hyperzip_core::ArchiveFormat::detect(&dropped[0]).is_some() {
            self.open_archive(dropped[0].clone());
        } else {
            self.comp_output = compute_unique_archive_path_for_many(&dropped, "zip")
                .to_string_lossy()
                .into_owned();
            self.comp_inputs = dropped;
            self.dialog = ActiveDialog::Compress;
        }
    }
}

impl eframe::App for HyperZipApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll_worker_messages();

        // Compact progress window for Windows Explorer right-click quick actions
        if self.quick_task.is_some() {
            self.render_quick_task_ui(ctx);
            return;
        }

        self.handle_dropped_files(ctx);

        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        // Spacebar instant preview shortcut (PRD Section 4.4.2)
        if ctx.input(|i| i.key_pressed(Key::Space)) && !ctx.wants_keyboard_input() {
            if let Some(row) = self.last_selected_row {
                self.preview_entry(ctx, row);
            }
        }

        // ======================== TOP TOOLBAR ========================
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("⚡ HyperZip V2.0")
                        .strong()
                        .size(16.0)
                        .color(Color32::from_rgb(80, 170, 255)),
                );
                ui.separator();

                if ui.button("📂 打开").clicked() {
                    if let Some(p) = rfd::FileDialog::new().pick_file() {
                        self.open_archive(p);
                    }
                }
                if ui.button("📦 新建压缩").clicked() {
                    self.dialog = ActiveDialog::Compress;
                }

                let has_archive = self.current_path.is_some();
                if ui
                    .add_enabled(has_archive && !self.busy, egui::Button::new("✨ 智能解压"))
                    .on_hover_text("单根目录直接解压；多散落文件自动建同名目录")
                    .clicked()
                {
                    if let Some(p) = self.current_path.clone() {
                        let dest = p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
                        self.run_extract(dest, true, false);
                    }
                }
                if ui
                    .add_enabled(has_archive && !self.busy, egui::Button::new("📤 解压到..."))
                    .clicked()
                {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.run_extract(dir, false, !self.selected_indices.is_empty());
                    }
                }

                let is_writable = self
                    .archive_info
                    .as_ref()
                    .map(|i| i.format.is_writable())
                    .unwrap_or(false);
                if ui
                    .add_enabled(
                        has_archive && is_writable && !self.busy,
                        egui::Button::new("➕ 添加文件"),
                    )
                    .clicked()
                {
                    if let Some(files) = rfd::FileDialog::new().pick_files() {
                        if let Some(arc) = self.current_path.clone() {
                            let cancel = CancelToken::new();
                            let opts = CompressOptions::default();
                            match HyperEngine::modify(
                                &arc,
                                &files,
                                &[],
                                None,
                                &opts,
                                if self.session_password.is_empty() {
                                    None
                                } else {
                                    Some(self.session_password.as_str())
                                },
                                self.config.auto_try_vault,
                                &cancel,
                            ) {
                                Ok(()) => self.open_archive(arc),
                                Err(e) => {
                                    self.status_message = format!("添加失败: {e}");
                                    self.status_is_error = true;
                                }
                            }
                        }
                    }
                }
                if ui
                    .add_enabled(
                        has_archive && is_writable && !self.selected_indices.is_empty() && !self.busy,
                        egui::Button::new("🗑 删除选中"),
                    )
                    .clicked()
                {
                    if let Some(arc) = self.current_path.clone() {
                        let to_del: Vec<String> = self
                            .selected_indices
                            .iter()
                            .filter_map(|&idx| self.entries.get(idx).map(|e| e.path.clone()))
                            .collect();
                        let cancel = CancelToken::new();
                        match HyperEngine::modify(
                            &arc,
                            &[],
                            &to_del,
                            None,
                            &CompressOptions::default(),
                            if self.session_password.is_empty() {
                                None
                            } else {
                                Some(self.session_password.as_str())
                            },
                            self.config.auto_try_vault,
                            &cancel,
                        ) {
                            Ok(()) => self.open_archive(arc),
                            Err(e) => {
                                self.status_message = format!("删除失败: {e}");
                                self.status_is_error = true;
                            }
                        }
                    }
                }

                ui.separator();
                if ui
                    .add_enabled(has_archive && !self.busy, egui::Button::new("🛡 校验"))
                    .clicked()
                {
                    self.run_test();
                }
                if ui.button("🔍 哈希").clicked() {
                    self.dialog = ActiveDialog::Hash;
                }
                if ui.button("🩹 恢复/修复").clicked() {
                    self.dialog = ActiveDialog::Recovery;
                }
                if ui.button("🔑 密码本").clicked() {
                    if let Ok(v) = PasswordVault::open_default() {
                        self.vault_entries = v.list();
                    }
                    self.dialog = ActiveDialog::Vault;
                }
                if ui.button("⚙ 设置").clicked() {
                    self.dialog = ActiveDialog::Settings;
                }

                ui.separator();
                if ui
                    .button("⚡ 100万条目演示")
                    .on_hover_text("测试 100 万文件条目虚拟滚动与毫秒筛选")
                    .clicked()
                {
                    self.load_million_entry_demo();
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("筛选:");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .desired_width(240.0)
                        .hint_text("输入关键字或正则..."),
                );
                if resp.changed() {
                    self.rebuild_filter_and_sort();
                }
                if ui.checkbox(&mut self.use_regex, "正则").changed() {
                    self.rebuild_filter_and_sort();
                }

                ui.separator();
                ui.label("编码:");
                let prev_enc = self.encoding;
                egui::ComboBox::from_id_salt("encoding_combo")
                    .selected_text(self.encoding.display_name())
                    .show_ui(ui, |ui| {
                        for &choice in EncodingChoice::all() {
                            ui.selectable_value(&mut self.encoding, choice, choice.display_name());
                        }
                    });
                if self.encoding != prev_enc {
                    self.config.default_encoding = self.encoding;
                    let _ = self.config.save();
                    let det = redecode_entries(&mut self.entries, self.encoding);
                    if let Some(ref mut info) = self.archive_info {
                        info.detected_encoding = det;
                    }
                    self.rebuild_filter_and_sort();
                }

                ui.separator();
                if ui
                    .add_enabled(
                        self.current_path.is_some() && !self.selected_indices.is_empty(),
                        egui::Button::new("🧲 拖出到桌面/资源管理器"),
                    )
                    .on_hover_text("通过 Windows IDataObject 虚拟文件流实时解压拖出选中文件")
                    .clicked()
                {
                    self.trigger_virtual_drag_out();
                }

                ui.toggle_value(&mut self.show_preview, "👁 预览面板 (Space)");
            });
            ui.add_space(4.0);
        });

        // ======================== STATUS BAR ========================
        egui::TopBottomPanel::bottom("statusbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.busy {
                    ui.spinner();
                    if let Some(ref p) = self.progress {
                        ui.add(
                            egui::ProgressBar::new((p.percent / 100.0).clamp(0.0, 1.0))
                                .desired_width(160.0)
                                .text(format!(
                                    "{:.1}% ({:.1} MB/s)",
                                    p.percent,
                                    p.speed_bytes_per_sec / (1024.0 * 1024.0)
                                )),
                        );
                    }
                    ui.label(&self.busy_label);
                    if ui.small_button("取消").clicked() {
                        self.cancel_token.cancel();
                    }
                } else {
                    let color = if self.status_is_error {
                        Color32::from_rgb(235, 85, 85)
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.colored_label(color, &self.status_message);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Hybrid P/E Core Scheduler Switcher
                    egui::ComboBox::from_id_salt("core_mode_bar")
                        .width(120.0)
                        .selected_text(match self.config.default_core_mode {
                            CoreMode::All => "🚀 全核极速",
                            CoreMode::POnly => "⚡ 仅性能核(P)",
                            CoreMode::EOnly => "🌙 静音后台(E)",
                        })
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(
                                    &mut self.config.default_core_mode,
                                    CoreMode::All,
                                    "🚀 全核极速 (All)",
                                )
                                .changed()
                            {
                                let _ = self.config.save();
                            }
                            if ui
                                .selectable_value(
                                    &mut self.config.default_core_mode,
                                    CoreMode::POnly,
                                    "⚡ 仅性能核 (P-Only)",
                                )
                                .changed()
                            {
                                let _ = self.config.save();
                            }
                            if ui
                                .selectable_value(
                                    &mut self.config.default_core_mode,
                                    CoreMode::EOnly,
                                    "🌙 静音后台 (E-Only)",
                                )
                                .changed()
                            {
                                let _ = self.config.save();
                            }
                        });

                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "SIMD: {} | {}核{} | 启动 {:.1}ms{}",
                            self.simd.best_path,
                            self.topo.logical_cores,
                            if self.topo.is_hybrid {
                                format!(
                                    "({}P+{}E)",
                                    self.topo.p_core_cpu_set_ids.len(),
                                    self.topo.e_core_cpu_set_ids.len()
                                )
                            } else {
                                String::new()
                            },
                            self.startup_ms,
                            if self.portable { " | 便携版" } else { "" }
                        ))
                        .small()
                        .weak(),
                    );
                });
            });
        });

        // ======================== PREVIEW SIDE PANEL ========================
        if self.show_preview {
            egui::SidePanel::right("preview_panel")
                .resizable(true)
                .default_width(420.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("内置轻量预览");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").clicked() {
                                self.show_preview = false;
                            }
                        });
                    });
                    ui.separator();
                    if let Some(ref content) = self.preview_content {
                        render_preview(ui, content, self.is_dark());
                    } else {
                        ui.label("双击文件或按空格键即可免解压预览文本、代码、JSON/XML、Markdown 或图片。");
                    }
                });
        }

        // ======================== MAIN VIRTUAL TABLE ========================
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(ref info) = self.archive_info {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(info.format.display_name());
                    ui.label(format!(
                        "条目: {}/{} | 原始: {} | 归档: {}",
                        self.filtered_indices.len(),
                        info.entry_count,
                        fmt_bytes(info.total_uncompressed),
                        fmt_bytes(info.archive_size)
                    ));
                    if info.has_encrypted_entries {
                        ui.colored_label(Color32::from_rgb(240, 190, 60), "🔒 AES加密");
                    }
                    if info.is_split {
                        ui.colored_label(
                            Color32::from_rgb(100, 190, 255),
                            format!("🧩 分卷({})", info.volume_count),
                        );
                    }
                    if info.has_recovery_record {
                        ui.colored_label(Color32::from_rgb(90, 210, 130), "🛡 含恢复记录");
                    }
                    if let Some(ref c) = info.comment {
                        ui.label(RichText::new(format!("💬 {c}")).weak());
                    }
                });
                ui.separator();
            }

            if self.entries.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        ui.heading("⚡ HyperZip V2.0 — Windows 极致性能多格式归档引擎");
                        ui.add_space(8.0);
                        ui.label("拖拽任意压缩包 (.zip/.7z/.tar.zst/.rar/.iso/.cab/.wim/.dmg/.vhd...) 至此窗口即可极速浏览");
                        ui.add_space(12.0);
                        if !self.config.recent_archives.is_empty() {
                            ui.label(RichText::new("最近打开:").strong());
                            let recents = self.config.recent_archives.clone();
                            for p in recents.into_iter().take(6) {
                                if ui.link(p.display().to_string()).clicked() {
                                    self.open_archive(p);
                                }
                            }
                        }
                    });
                });
            } else {
                self.render_virtual_entry_table(ctx, ui);
            }
        });

        // ======================== MODAL DIALOGS ========================
        self.render_dialogs(ctx);
    }
}

impl HyperZipApp {
    fn render_quick_task_ui(&mut self, ctx: &Context) {
        const AUTO_CLOSE_SECS: f32 = 2.5;

        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        let mut should_close = false;
        let mut should_expand_main = false;
        let mut should_retry = false;
        let mut open_location: Option<(PathBuf, bool)> = None;

        // Check auto-close countdown when finished cleanly
        if !self.busy && !self.status_is_error {
            if let Some(ref qt) = self.quick_task {
                if qt.auto_close {
                    if let Some(done_at) = qt.completed_at {
                        if done_at.elapsed().as_secs_f32() >= AUTO_CLOSE_SECS {
                            should_close = true;
                        } else {
                            ctx.request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    }
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(ref mut qt) = self.quick_task else {
                return;
            };

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&qt.title)
                        .strong()
                        .size(16.0)
                        .color(Color32::from_rgb(80, 170, 255)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("SIMD: {}", self.simd.best_path))
                            .small()
                            .weak(),
                    );
                });
            });
            ui.separator();

            if qt.source_paths.len() == 1 {
                ui.label(format!("源路径: {}", qt.source_paths[0].display()));
            } else {
                let preview_names: Vec<String> = qt
                    .source_paths
                    .iter()
                    .take(4)
                    .map(|p| {
                        p.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| p.display().to_string())
                    })
                    .collect();
                let suffix = if qt.source_paths.len() > 4 {
                    format!(" 等 {} 项", qt.source_paths.len())
                } else {
                    String::new()
                };
                ui.label(format!(
                    "源文件 ({} 项): {}{}",
                    qt.source_paths.len(),
                    preview_names.join("、"),
                    suffix
                ));
            }
            ui.label(format!("目标路径: {}", qt.dest_path.display()));
            ui.add_space(8.0);

            if self.busy {
                if let Some(ref p) = self.progress {
                    ui.add(
                        egui::ProgressBar::new((p.percent / 100.0).clamp(0.0, 1.0))
                            .show_percentage()
                            .text(format!(
                                "{:.1}%  •  {:.1} MB/s  •  {}/{} 项",
                                p.percent,
                                p.speed_bytes_per_sec / (1024.0 * 1024.0),
                                p.processed_entries,
                                p.total_entries
                            )),
                    );
                    if !p.current_item.is_empty() {
                        ui.label(RichText::new(&p.current_item).small().weak());
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(&self.busy_label);
                    });
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("取消操作").clicked() {
                        self.cancel_token.cancel();
                    }
                });
            } else if qt.password_needed {
                ui.colored_label(
                    Color32::from_rgb(240, 185, 65),
                    "🔒 此压缩包已加密，请输入密码后继续解压：",
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.session_password)
                            .password(true)
                            .hint_text("输入归档密码...")
                            .desired_width(260.0),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.button("🔓 解锁并继续").clicked() || enter {
                        should_retry = true;
                    }
                    if ui.button("关闭").clicked() {
                        should_close = true;
                    }
                });
            } else if self.status_is_error {
                ui.colored_label(Color32::from_rgb(235, 85, 85), &self.status_message);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("🔄 重试").clicked() {
                        should_retry = true;
                    }
                    if ui.button("打开主界面").clicked() {
                        should_expand_main = true;
                    }
                    if ui.button("关闭").clicked() {
                        should_close = true;
                    }
                });
            } else {
                ui.colored_label(Color32::from_rgb(80, 200, 120), format!("✔ {}", self.status_message));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if let Some(ref res_path) = qt.result_path {
                        let btn_text = if qt.reveal_file {
                            "📂 在资源管理器中定位"
                        } else {
                            "📂 打开输出文件夹"
                        };
                        if ui.button(btn_text).clicked() {
                            qt.auto_close = false;
                            open_location = Some((res_path.clone(), qt.reveal_file));
                        }
                    }
                    if ui.button("打开主界面").clicked() {
                        should_expand_main = true;
                    }
                    if qt.auto_close {
                        let rem = qt
                            .completed_at
                            .map(|t| (AUTO_CLOSE_SECS - t.elapsed().as_secs_f32()).max(0.0))
                            .unwrap_or(0.0);
                        if ui.button(format!("保持窗口 ({:.1}s)", rem)).clicked() {
                            qt.auto_close = false;
                        }
                    }
                    if ui.button("关闭").clicked() {
                        should_close = true;
                    }
                });
            }
        });

        if let Some((path, reveal)) = open_location {
            open_in_explorer(&path, reveal);
        }

        if should_retry {
            if let Some(ref mut qt) = self.quick_task {
                qt.password_needed = false;
                qt.completed_at = None;
                qt.auto_close = true;
                let srcs = qt.source_paths.clone();
                let dst = qt.dest_path.clone();
                let kind = qt.kind;
                match kind {
                    QuickTaskKind::SmartExtract => {
                        if let Some(src) = srcs.into_iter().next() {
                            self.run_extract_for(src, dst, true, Vec::new());
                        }
                    }
                    QuickTaskKind::ExtractHere | QuickTaskKind::ExtractToDest => {
                        if let Some(src) = srcs.into_iter().next() {
                            self.run_extract_for(src, dst, false, Vec::new());
                        }
                    }
                    QuickTaskKind::QuickAddZip => {
                        let opts = CompressOptions {
                            preset: CompressionPreset::Fast,
                            smart_store: true,
                            solid_type_cluster: false,
                            core_mode: self.config.default_core_mode,
                            ..Default::default()
                        };
                        self.run_compress_with(dst, srcs, opts);
                    }
                    QuickTaskKind::QuickAdd7z => {
                        let opts = CompressOptions {
                            preset: CompressionPreset::Ultra,
                            smart_store: true,
                            solid_type_cluster: true,
                            core_mode: self.config.default_core_mode,
                            ..Default::default()
                        };
                        self.run_compress_with(dst, srcs, opts);
                    }
                }
            }
        }

        if should_expand_main {
            let open_candidate = self.quick_task.as_ref().and_then(|qt| match qt.kind {
                QuickTaskKind::SmartExtract
                | QuickTaskKind::ExtractHere
                | QuickTaskKind::ExtractToDest => qt.source_paths.first().cloned(),
                QuickTaskKind::QuickAddZip | QuickTaskKind::QuickAdd7z => qt.result_path.clone(),
            });
            self.quick_task = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                "HyperZip V2.0 — 极致性能多格式压缩与解压工具".to_string(),
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(800.0, 520.0)));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1180.0, 740.0)));
            if let Some(p) = open_candidate {
                if p.is_file() && hyperzip_core::ArchiveFormat::detect(&p).is_some() {
                    self.open_archive(p);
                }
            }
        }

        if should_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn render_virtual_entry_table(&mut self, ctx: &Context, ui: &mut Ui) {
        let mut preview_req: Option<usize> = None;
        let mut sort_toggle: Option<SortColumn> = None;

        let total_rows = self.filtered_indices.len();
        let table = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::remainder().at_least(260.0))
            .column(Column::initial(95.0).at_least(70.0))
            .column(Column::initial(95.0).at_least(70.0))
            .column(Column::initial(90.0).at_least(60.0))
            .column(Column::initial(145.0).at_least(90.0))
            .sense(egui::Sense::click());

        table
            .header(22.0, |mut header| {
                header.col(|ui| {
                    if ui.selectable_label(self.sort_col == SortColumn::Name, "名称").clicked() {
                        sort_toggle = Some(SortColumn::Name);
                    }
                });
                header.col(|ui| {
                    if ui.selectable_label(self.sort_col == SortColumn::Size, "原始大小").clicked() {
                        sort_toggle = Some(SortColumn::Size);
                    }
                });
                header.col(|ui| {
                    if ui.selectable_label(self.sort_col == SortColumn::Packed, "压缩后").clicked() {
                        sort_toggle = Some(SortColumn::Packed);
                    }
                });
                header.col(|ui| {
                    if ui.selectable_label(self.sort_col == SortColumn::Method, "算法").clicked() {
                        sort_toggle = Some(SortColumn::Method);
                    }
                });
                header.col(|ui| {
                    ui.strong("修改时间");
                });
            })
            .body(|body| {
                // O(1) virtual row rendering — smoothly handles 1,000,000+ entries!
                body.rows(20.0, total_rows, |mut row| {
                    let vis_idx = row.index();
                    let entry_idx = self.filtered_indices[vis_idx];
                    let entry = &self.entries[entry_idx];
                    let is_selected = self.selected_indices.contains(&entry_idx);
                    row.set_selected(is_selected);

                    row.col(|ui| {
                        let icon = if entry.is_dir {
                            "📁"
                        } else if entry.encrypted {
                            "🔒"
                        } else {
                            "📄"
                        };
                        ui.label(format!("{icon} {}", entry.path));
                    });
                    row.col(|ui| {
                        ui.label(if entry.is_dir {
                            String::new()
                        } else {
                            fmt_bytes(entry.size)
                        });
                    });
                    row.col(|ui| {
                        ui.label(if entry.compressed_size > 0 {
                            fmt_bytes(entry.compressed_size)
                        } else {
                            "-".to_string()
                        });
                    });
                    row.col(|ui| {
                        ui.label(&entry.method);
                    });
                    row.col(|ui| {
                        ui.label(entry.modified.as_deref().unwrap_or("-"));
                    });

                    let resp = row.response();
                    if resp.clicked() {
                        let ctrl = ctx.input(|i| i.modifiers.ctrl);
                        if !ctrl {
                            self.selected_indices.clear();
                        }
                        if is_selected && ctrl {
                            self.selected_indices.remove(&entry_idx);
                        } else {
                            self.selected_indices.insert(entry_idx);
                        }
                        self.last_selected_row = Some(entry_idx);
                    }
                    if resp.double_clicked() {
                        preview_req = Some(entry_idx);
                    }
                });
            });

        if let Some(col) = sort_toggle {
            if self.sort_col == col {
                self.sort_asc = !self.sort_asc;
            } else {
                self.sort_col = col;
                self.sort_asc = true;
            }
            self.rebuild_filter_and_sort();
        }
        if let Some(idx) = preview_req {
            self.preview_entry(ctx, idx);
        }
    }

    fn render_dialogs(&mut self, ctx: &Context) {
        match self.dialog {
            ActiveDialog::None => {}
            ActiveDialog::Compress => self.render_compress_dialog(ctx),
            ActiveDialog::Hash => self.render_hash_dialog(ctx),
            ActiveDialog::Recovery => self.render_recovery_dialog(ctx),
            ActiveDialog::Vault => self.render_vault_dialog(ctx),
            ActiveDialog::Settings => self.render_settings_dialog(ctx),
            ActiveDialog::PasswordPrompt => self.render_password_dialog(ctx),
        }
    }

    fn render_compress_dialog(&mut self, ctx: &Context) {
        let mut open = true;
        egui::Window::new("📦 新建压缩归档")
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("选择文件...").clicked() {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            self.comp_inputs.extend(files);
                            if self.comp_output.is_empty() {
                                if let Some(f) = self.comp_inputs.first() {
                                    self.comp_output = format!("{}.zip", f.display());
                                }
                            }
                        }
                    }
                    if ui.button("选择文件夹...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            if self.comp_output.is_empty() {
                                self.comp_output = format!("{}.7z", dir.display());
                            }
                            self.comp_inputs.push(dir);
                        }
                    }
                    if ui.button("清空").clicked() {
                        self.comp_inputs.clear();
                    }
                    ui.label(format!("已选 {} 项", self.comp_inputs.len()));
                });

                ui.horizontal(|ui| {
                    ui.label("输出路径:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.comp_output)
                            .desired_width(340.0)
                            .hint_text("支持 .zip / .7z / .tar.zst / .tar.gz / .tar.xz / .tar.bz2"),
                    );
                    if ui.button("浏览...").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("ZIP", &["zip"])
                            .add_filter("7-Zip", &["7z"])
                            .add_filter("TAR.ZST (流式)", &["tar.zst"])
                            .add_filter("TAR.GZ (流式)", &["tar.gz"])
                            .save_file()
                        {
                            self.comp_output = p.to_string_lossy().into_owned();
                        }
                    }
                });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("压缩预设:");
                    ui.selectable_value(&mut self.comp_preset, CompressionPreset::Fast, "极速 (Zstd Lv1-3)");
                    ui.selectable_value(&mut self.comp_preset, CompressionPreset::Balanced, "均衡 (默认)");
                    ui.selectable_value(&mut self.comp_preset, CompressionPreset::Ultra, "极限 (7z Ultra)");
                    ui.selectable_value(&mut self.comp_preset, CompressionPreset::Custom, "自定义");
                });

                if self.comp_preset == CompressionPreset::Custom {
                    ui.horizontal(|ui| {
                        ui.label("算法:");
                        egui::ComboBox::from_id_salt("custom_codec")
                            .selected_text(format!("{:?}", self.comp_codec))
                            .show_ui(ui, |ui| {
                                for c in [
                                    CodecChoice::Auto,
                                    CodecChoice::Store,
                                    CodecChoice::Deflate,
                                    CodecChoice::Zstd,
                                    CodecChoice::Lzma2,
                                    CodecChoice::Lzma,
                                    CodecChoice::BZip2,
                                    CodecChoice::Ppmd,
                                ] {
                                    ui.selectable_value(&mut self.comp_codec, c, format!("{c:?}"));
                                }
                            });
                        ui.add(egui::Slider::new(&mut self.comp_level, 1..=19).text("等级"));
                        ui.add(egui::Slider::new(&mut self.comp_dict_mb, 1..=128).text("字典 MB"));
                    });
                }

                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.comp_smart_store, "Smart Store (智能跳过图片/视频/PDF)");
                    ui.checkbox(&mut self.comp_solid_cluster, "类型聚类固实排序");
                });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("AES-256 密码:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.comp_password)
                            .password(true)
                            .desired_width(180.0),
                    );
                    ui.checkbox(&mut self.comp_encrypt_headers, "加密文件名 (.7z)");
                });

                ui.horizontal(|ui| {
                    ui.label("归档注释 (.zip):");
                    ui.text_edit_singleline(&mut self.comp_comment);
                });

                ui.horizontal(|ui| {
                    ui.label("分卷大小:");
                    let split_labels = ["不分卷", "100 MB", "500 MB", "2 GB", "4 GB", "FAT32 (4095 MB)"];
                    egui::ComboBox::from_id_salt("split_combo")
                        .selected_text(split_labels[self.comp_split_idx])
                        .show_ui(ui, |ui| {
                            for (i, label) in split_labels.iter().enumerate() {
                                ui.selectable_value(&mut self.comp_split_idx, i, *label);
                            }
                        });
                    ui.add(
                        egui::Slider::new(&mut self.comp_recovery_pct, 0..=30)
                            .text("恢复记录 % (.hrr)"),
                    );
                });

                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("🚀 开始压缩").clicked() {
                        self.run_compress();
                    }
                    if ui.button("取消").clicked() {
                        self.dialog = ActiveDialog::None;
                    }
                });
            });
        if !open {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_hash_dialog(&mut self, ctx: &Context) {
        let mut open = true;
        egui::Window::new("🔍 一键完整性校验 (BLAKE3 / SHA-256 / CRC32)")
            .open(&mut open)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.hash_target);
                    if ui.button("选择文件...").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_file() {
                            self.hash_target = p.to_string_lossy().into_owned();
                            self.run_hash_file(p);
                        }
                    }
                    if ui.button("计算哈希").clicked() && !self.hash_target.is_empty() {
                        self.run_hash_file(PathBuf::from(&self.hash_target));
                    }
                });

                ui.horizontal(|ui| {
                    if ui.button("导出 .sha256 清单").clicked() && !self.hash_target.is_empty() {
                        if let Some(out) = rfd::FileDialog::new()
                            .set_file_name("checksums.sha256")
                            .save_file()
                        {
                            let _ = hash::export_manifest(
                                &[PathBuf::from(&self.hash_target)],
                                HashAlgorithm::Sha256,
                                &out,
                                None,
                            );
                            self.status_message = format!("已导出清单: {}", out.display());
                        }
                    }
                    if ui.button("校验 .sha256 / .blake3 清单...").clicked() {
                        if let Some(m) = rfd::FileDialog::new().pick_file() {
                            let tx = self.tx.clone();
                            self.busy = true;
                            std::thread::spawn(move || {
                                match hash::verify_manifest(&m, None, None) {
                                    Ok(rep) => {
                                        let _ = tx.send(WorkerMsg::ManifestDone(rep));
                                    }
                                    Err(e) => {
                                        let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                    }
                                }
                            });
                        }
                    }
                });

                if let Some(ref h) = self.hash_result {
                    ui.separator();
                    ui.label(format!("文件: {} ({})", h.path.display(), fmt_bytes(h.size)));
                    for (label, val) in [
                        ("BLAKE3", &h.blake3),
                        ("SHA-256", &h.sha256),
                        ("CRC32", &h.crc32),
                    ] {
                        ui.horizontal(|ui| {
                            ui.strong(format!("{label:<8}"));
                            ui.label(RichText::new(val).monospace().size(11.5));
                            if ui.small_button("复制").clicked() {
                                ui.ctx().copy_text(val.clone());
                            }
                        });
                    }
                }

                if let Some(ref rep) = self.manifest_report {
                    ui.separator();
                    ui.strong(format!(
                        "清单校验结果: {} 通过 / {} 失败",
                        rep.passed, rep.failed
                    ));
                    for e in &rep.entries {
                        ui.label(format!(
                            "[{}] {}",
                            if e.ok { "OK" } else { "FAIL" },
                            e.file.display()
                        ));
                    }
                }
            });
        if !open {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_recovery_dialog(&mut self, ctx: &Context) {
        let mut open = true;
        egui::Window::new("🩹 Reed-Solomon 恢复记录 & 损坏归档修复")
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("目标归档:");
                    ui.text_edit_singleline(&mut self.rec_target);
                    if ui.button("浏览...").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_file() {
                            self.rec_target = p.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.add(egui::Slider::new(&mut self.rec_redundancy, 5..=50).text("纠错冗余度 %"));

                ui.horizontal(|ui| {
                    if ui.button("生成 .hrr 恢复记录").clicked() && !self.rec_target.is_empty() {
                        let p = PathBuf::from(&self.rec_target);
                        let pct = self.rec_redundancy;
                        let tx = self.tx.clone();
                        self.busy = true;
                        std::thread::spawn(move || {
                            match recovery::create_recovery_record(&p, pct, None) {
                                Ok(rep) => {
                                    let _ = tx.send(WorkerMsg::RecoveryCreateDone(rep));
                                }
                                Err(e) => {
                                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                }
                            }
                        });
                    }
                    if ui.button("校验 .hrr").clicked() && !self.rec_target.is_empty() {
                        let p = PathBuf::from(&self.rec_target);
                        let hrr = recovery::default_recovery_path(&p);
                        let tx = self.tx.clone();
                        self.busy = true;
                        std::thread::spawn(move || {
                            match recovery::verify_recovery_record(&p, &hrr) {
                                Ok(rep) => {
                                    let _ = tx.send(WorkerMsg::RecoveryVerifyDone(rep));
                                }
                                Err(e) => {
                                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                }
                            }
                        });
                    }
                    if ui.button("用 .hrr 自动修复").clicked() && !self.rec_target.is_empty() {
                        let p = PathBuf::from(&self.rec_target);
                        let hrr = recovery::default_recovery_path(&p);
                        let tx = self.tx.clone();
                        self.busy = true;
                        std::thread::spawn(move || {
                            match recovery::repair_with_recovery_record(&p, &hrr) {
                                Ok(rep) => {
                                    let _ = tx.send(WorkerMsg::RecoveryRepairDone(rep));
                                }
                                Err(e) => {
                                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                }
                            }
                        });
                    }
                    if ui.button("抢救损坏 ZIP...").clicked() && !self.rec_target.is_empty() {
                        if let Some(out_dir) = rfd::FileDialog::new().pick_folder() {
                            let p = PathBuf::from(&self.rec_target);
                            let tx = self.tx.clone();
                            let opts = ExtractOptions {
                                encoding: self.encoding,
                                fault_policy: FaultPolicy::BestEffortRecover,
                                ..Default::default()
                            };
                            self.busy = true;
                            std::thread::spawn(move || {
                                let cancel = CancelToken::new();
                                match HyperEngine::repair(&p, &out_dir, &opts, &cancel) {
                                    Ok(rep) => {
                                        let _ = tx.send(WorkerMsg::RepairDone(rep));
                                    }
                                    Err(e) => {
                                        let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                    }
                                }
                            });
                        }
                    }
                });

                if !self.rec_status.is_empty() {
                    ui.separator();
                    ui.label(&self.rec_status);
                }
            });
        if !open {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_vault_dialog(&mut self, ctx: &Context) {
        let mut open = true;
        egui::Window::new("🔑 本地安全密码本 (Windows DPAPI 加密)")
            .open(&mut open)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.checkbox(
                    &mut self.config.auto_try_vault,
                    "打开加密归档时静默自动尝试密码本",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.vault_new_label)
                            .hint_text("标签 (如: 工作常用)")
                            .desired_width(140.0),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.vault_new_password)
                            .password(true)
                            .hint_text("密码")
                            .desired_width(150.0),
                    );
                    if ui.button("保存").clicked()
                        && !self.vault_new_label.is_empty()
                        && !self.vault_new_password.is_empty()
                    {
                        if let Ok(mut v) = PasswordVault::open_default() {
                            let _ = v.add(&self.vault_new_label, &self.vault_new_password);
                            self.vault_entries = v.list();
                            self.vault_new_label.clear();
                            self.vault_new_password.clear();
                        }
                    }
                });
                ui.separator();
                let mut remove_id = None;
                for item in &self.vault_entries {
                    ui.horizontal(|ui| {
                        ui.label(format!("[#{}] {} ({})", item.id, item.label, &item.created_at[..10]));
                        if ui.small_button("删除").clicked() {
                            remove_id = Some(item.id);
                        }
                    });
                }
                if let Some(id) = remove_id {
                    if let Ok(mut v) = PasswordVault::open_default() {
                        let _ = v.remove(id);
                        self.vault_entries = v.list();
                    }
                }
            });
        if !open {
            let _ = self.config.save();
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_settings_dialog(&mut self, ctx: &Context) {
        let mut open = true;
        egui::Window::new("⚙ HyperZip V2.0 设置与系统集成")
            .open(&mut open)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("界面主题:");
                    let prev = self.config.theme;
                    ui.selectable_value(&mut self.config.theme, ThemeMode::System, "跟随 Windows");
                    ui.selectable_value(&mut self.config.theme, ThemeMode::Dark, "深色");
                    ui.selectable_value(&mut self.config.theme, ThemeMode::Light, "浅色");
                    if self.config.theme != prev {
                        self.apply_theme(ctx);
                    }
                });

                ui.separator();
                ui.strong("安全防护盾 (Security Shield):");
                ui.add(
                    egui::Slider::new(&mut self.config.security.max_compression_ratio, 20.0..=500.0)
                        .text("Zip Bomb 压缩比熔断阈值"),
                );
                ui.checkbox(
                    &mut self.config.security.block_symlink_escape,
                    "拦截符号链接路径逃逸 (Symlink Escape)",
                );
                ui.checkbox(
                    &mut self.config.security.block_ntfs_ads,
                    "拦截 NTFS 备用数据流 (ADS)",
                );

                ui.separator();
                ui.strong("Windows 11 / 10 右键菜单与文件关联:");
                if self.portable {
                    ui.colored_label(
                        Color32::from_rgb(100, 200, 140),
                        "当前处于单文件便携模式（零注册表写入，配置保存在程序同目录）。",
                    );
                } else {
                    ui.horizontal(|ui| {
                        if ui.button("注册右键菜单 + 文件关联").clicked() {
                            if let Ok(exe) = std::env::current_exe() {
                                let dir = exe.parent().unwrap_or_else(|| Path::new("."));
                                let cli = dir.join("hzip.exe");
                                let dll = dir.join("hyperzip_shell.dll");
                                let dll_opt = if dll.exists() { Some(dll.as_path()) } else { None };
                                match hyperzip_win::shell_reg::register_shell_integration(
                                    &exe, &cli, dll_opt, true,
                                ) {
                                    Ok(()) => {
                                        self.status_message = "已成功注册 Windows 右键菜单与文件关联".to_string();
                                        self.status_is_error = false;
                                    }
                                    Err(e) => {
                                        self.status_message = format!("注册失败: {e}");
                                        self.status_is_error = true;
                                    }
                                }
                            }
                        }
                        if ui.button("卸载右键菜单").clicked() {
                            match hyperzip_win::shell_reg::unregister_shell_integration() {
                                Ok(()) => {
                                    self.status_message = "已清除 Windows 右键菜单注册项".to_string();
                                    self.status_is_error = false;
                                }
                                Err(e) => {
                                    self.status_message = format!("卸载失败: {e}");
                                    self.status_is_error = true;
                                }
                            }
                        }
                    });
                }

                ui.separator();
                if ui.button("保存设置").clicked() {
                    let _ = self.config.save();
                    self.dialog = ActiveDialog::None;
                }
            });
        if !open {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_password_dialog(&mut self, ctx: &Context) {
        let mut open = true;
        egui::Window::new("🔒 输入归档密码")
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label("此压缩包已加密，请输入密码（也会自动尝试 DPAPI 密码本）:");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.session_password)
                        .password(true)
                        .desired_width(240.0),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.button("解锁").clicked() || enter {
                    self.dialog = ActiveDialog::None;
                    if let Some(p) = self.current_path.clone() {
                        self.open_archive(p);
                    }
                }
            });
        if !open {
            self.dialog = ActiveDialog::None;
        }
    }
}

fn compute_unique_archive_path_for_many(sources: &[PathBuf], ext: &str) -> PathBuf {
    if sources.len() <= 1 {
        if let Some(first) = sources.first() {
            return compute_unique_archive_path(first, ext);
        }
        return PathBuf::from(format!("archive.{ext}"));
    }

    // For multi-select: place the combined archive in the first item's parent directory
    // and name it after the parent folder (like WinRAR / 7-Zip / Bandizip).
    let parent = sources[0]
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let base = parent
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("archive");

    let collides = |candidate: &Path| sources.iter().any(|s| s == candidate) || candidate.exists();

    let first = parent.join(format!("{base}.{ext}"));
    if !collides(&first) {
        return first;
    }
    for n in 1..1000u32 {
        let candidate = parent.join(format!("{base} ({n}).{ext}"));
        if !collides(&candidate) {
            return candidate;
        }
    }
    parent.join(format!("{base}_archive.{ext}"))
}

fn compute_unique_archive_path(source: &Path, ext: &str) -> PathBuf {
    let parent = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // Keep full folder name even if folder contains dots (e.g. `v1.2.3` -> `v1.2.3.zip`)
    let base = if source.is_dir() {
        source.file_name()
    } else {
        source.file_stem().or_else(|| source.file_name())
    }
    .and_then(|s| s.to_str())
    .filter(|s| !s.is_empty())
    .unwrap_or("archive");

    let first = parent.join(format!("{base}.{ext}"));
    if first != source && !first.exists() {
        return first;
    }
    for n in 1..1000u32 {
        let candidate = parent.join(format!("{base} ({n}).{ext}"));
        if candidate != source && !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{base}_archive.{ext}"))
}

fn open_in_explorer(path: &Path, reveal_file: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if reveal_file && path.is_file() {
            let escaped = path.to_string_lossy().replace('"', "");
            let _ = std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{escaped}\""))
                .spawn();
        } else {
            let target = if path.is_dir() {
                path
            } else {
                path.parent().unwrap_or(path)
            };
            let _ = std::process::Command::new("explorer.exe")
                .arg(target)
                .spawn();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (path, reveal_file);
    }
}

fn fmt_bytes(b: u64) -> String {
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
