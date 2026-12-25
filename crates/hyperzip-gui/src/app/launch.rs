//! Command-line and Explorer launch action dispatch.

use super::*;

/// Launch action parsed from command-line arguments (including Windows Explorer context menu verbs).
#[derive(Debug, Clone)]
pub enum LaunchAction {
    Normal,
    RegisterShellSilent,
    UnregisterShellSilent,
    SmartExtract(Vec<PathBuf>),
    ExtractHere(Vec<PathBuf>),
    ExtractTo(Vec<PathBuf>),
    ExtractToDest {
        archives: Vec<PathBuf>,
        dest: PathBuf,
    },
    QuickAddZip(Vec<PathBuf>),
    QuickAdd7z(Vec<PathBuf>),
    QuickAddEachZip(Vec<PathBuf>),
    QuickAddEach7z(Vec<PathBuf>),
    ExtractEach(Vec<PathBuf>),
    ConvertBatchTo7z(Vec<PathBuf>),
    ConvertBatchToTarZst(Vec<PathBuf>),
    AddDialog(Vec<PathBuf>),
    HashFiles(Vec<PathBuf>),
    /// One or more bare paths passed on the command line (typically a Windows drag-and-drop
    /// onto the exe icon). The batch is classified in `dispatch_launch_action`: known archive
    /// files are opened, everything else is presented as a "compress these files" task.
    OpenPaths(Vec<PathBuf>),
}

pub(crate) fn is_desktop_dir(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name == "desktop" || name == "桌面"
}

impl HyperZipApp {
    pub(super) fn dispatch_launch_action(&mut self, action: LaunchAction) {
        match action {
            LaunchAction::Normal
            | LaunchAction::RegisterShellSilent
            | LaunchAction::UnregisterShellSilent => {}

            LaunchAction::SmartExtract(archives) => {
                if archives.len() > 1 {
                    let first = archives[0].clone();
                    let dest = first
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf();
                    let count = archives.len();
                    self.current_path = Some(first);
                    self.quick_task = Some(QuickTaskState {
                        title: crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::BatchSmartExtract,
                        )
                        .replace("{count}", &count.to_string()),
                        source_paths: archives.clone(),
                        dest_path: dest,
                        kind: QuickTaskKind::ExtractEach,
                        result_path: None,
                        reveal_file: false,
                        completed_at: None,
                        auto_close: true,
                        password_needed: false,
                        confirm_new_folder: None,
                    });
                    self.run_extract_each_with(archives, None);
                    return;
                }
                let Some(first) = archives.first().cloned() else {
                    return;
                };
                let dest = first
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                let title = if archives.len() > 1 {
                    crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::BatchSmartExtract,
                    )
                    .replace("{count}", &archives.len().to_string())
                } else {
                    crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::SmartExtractLabel,
                    )
                    .to_string()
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
                    crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::BatchExtractHere,
                    )
                    .replace("{count}", &archives.len().to_string())
                } else {
                    crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::ExtractHereLabel,
                    )
                    .to_string()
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
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ExtractToLabel)
                        .to_string()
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
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::QuickZipLabel)
                        .to_string()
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
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::Quick7zLabel)
                        .to_string()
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

            LaunchAction::QuickAddEachZip(sources) => {
                if sources.is_empty() {
                    return;
                }
                let opts = CompressOptions {
                    format: Some(hyperzip_core::ArchiveFormat::Zip),
                    preset: CompressionPreset::Fast,
                    smart_store: true,
                    solid_type_cluster: false,
                    core_mode: self.config.default_core_mode,
                    ..Default::default()
                };
                self.run_compress_each_with(sources, hyperzip_core::ArchiveFormat::Zip, opts);
            }

            LaunchAction::QuickAddEach7z(sources) => {
                if sources.is_empty() {
                    return;
                }
                let opts = CompressOptions {
                    format: Some(hyperzip_core::ArchiveFormat::SevenZ),
                    preset: CompressionPreset::Ultra,
                    smart_store: true,
                    solid_type_cluster: true,
                    core_mode: self.config.default_core_mode,
                    ..Default::default()
                };
                self.run_compress_each_with(sources, hyperzip_core::ArchiveFormat::SevenZ, opts);
            }

            LaunchAction::ExtractEach(archives) => {
                if archives.is_empty() {
                    return;
                }
                let first = archives[0].clone();
                let base = first
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();
                let count = archives.len();
                self.current_path = Some(first);
                self.quick_task = Some(QuickTaskState {
                    title: crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::BatchSmartExtract,
                    )
                    .replace("{count}", &count.to_string()),
                    source_paths: archives.clone(),
                    dest_path: base,
                    kind: QuickTaskKind::ExtractEach,
                    result_path: None,
                    reveal_file: false,
                    completed_at: None,
                    auto_close: true,
                    password_needed: false,
                    confirm_new_folder: None,
                });
                self.run_extract_each_with(archives, None);
            }

            LaunchAction::ConvertBatchTo7z(archives) => {
                self.batch_convert_modal = Some(BatchConvertDialogState::new(
                    archives,
                    hyperzip_core::ArchiveFormat::SevenZ,
                ));
            }

            LaunchAction::ConvertBatchToTarZst(archives) => {
                self.batch_convert_modal = Some(BatchConvertDialogState::new(
                    archives,
                    hyperzip_core::ArchiveFormat::TarZst,
                ));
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
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::HashNotFile,
                    )
                    .replace(
                        "{path}",
                        &paths
                            .first()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                    );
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
                        self.status_message = crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::DroppedOpenedCompress,
                        )
                        .to_string();
                        self.status_is_error = false;
                    }
                    self.dialog = ActiveDialog::Compress;
                }
            }
        }
    }
}
