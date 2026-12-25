use super::*;

impl HyperZipApp {
    pub(crate) fn run_compress(&mut self) {
        if self.comp_inputs.is_empty() || self.comp_output.trim().is_empty() {
            self.status_message = crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::SelectInputOutput,
            )
            .to_string();
            self.status_is_error = true;
            return;
        }
        let opts = self.build_compress_options();

        if self.comp_save_to_vault && !self.comp_password.is_empty() {
            if let Ok(mut v) = PasswordVault::open_default() {
                let label = PathBuf::from(self.comp_output.trim())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("archive")
                    .to_string();
                let _ = v.add(label, &self.comp_password);
                self.vault_entries = v.list();
            }
        }

        let out_path = PathBuf::from(self.comp_output.trim());
        let inputs = self.comp_inputs.clone();
        self.dialog = ActiveDialog::None;
        self.run_compress_with(out_path, inputs, opts);
    }

    /// Build the [`CompressOptions`] struct from the current dialog field values.
    pub(super) fn build_compress_options(&self) -> CompressOptions {
        let split_volume_size = if self.comp_split_mb > 0 {
            Some(self.comp_split_mb as u64 * 1024 * 1024)
        } else {
            None
        };

        CompressOptions {
            format: None,
            preset: self.comp_preset,
            codec: self.comp_codec,
            level: Some(self.comp_level),
            dict_size_mb: Some(self.comp_dict_mb),
            block_size_mb: Some(16),
            smart_store: self.comp_smart_store,
            solid_type_cluster: self.comp_solid_cluster,
            zip_mt_zstd: self.comp_zip_mt_parallel,
            exclude_patterns: self
                .comp_exclude
                .split([',', ';', '\n'])
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            respect_gitignore: false,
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
            privacy_mode: self.comp_privacy_mode,
            delete_sources_after_compress: self.comp_delete_sources,
        }
    }

    /// Enqueue the current compress dialog configuration as a background queue
    /// task (instead of starting it immediately).
    pub(crate) fn enqueue_compress_from_dialog(&mut self) {
        if self.comp_inputs.is_empty() || self.comp_output.trim().is_empty() {
            self.status_message = crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::SelectInputOutput,
            )
            .to_string();
            self.status_is_error = true;
            return;
        }
        let opts = self.build_compress_options();
        let out_path = PathBuf::from(self.comp_output.trim());
        let inputs = self.comp_inputs.clone();
        self.dialog = ActiveDialog::None;
        self.enqueue(QueueOp::Compress {
            out_path,
            inputs,
            opts,
        });
        self.queue_panel_open = true;
    }

    pub(crate) fn run_compress_with(
        &mut self,
        out_path: PathBuf,
        inputs: Vec<PathBuf>,
        opts: CompressOptions,
    ) {
        use crate::ui::i18n::{tr, Msg};
        let lang = self.config.language;
        self.busy = true;
        self.status_is_error = false;
        self.busy_label =
            tr(lang, Msg::BusyCompressing).replace("{out}", &out_path.display().to_string());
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
                    let msg = tr(lang, Msg::CompressDoneWorker)
                        .replace("{out}", &rep.output_path.display().to_string())
                        .replace("{in}", &fmt_bytes(rep.total_input_bytes))
                        .replace("{out2}", &fmt_bytes(rep.archive_bytes))
                        .replace("{vol}", &rep.volumes.len().to_string())
                        .replace("{ms}", &rep.elapsed_ms.to_string());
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

    /// Batch-compress each input file/folder into its own separate archive next to the input.
    pub(crate) fn run_compress_each_with(
        &mut self,
        inputs: Vec<PathBuf>,
        format: hyperzip_core::ArchiveFormat,
        opts: CompressOptions,
    ) {
        self.busy = true;
        self.status_is_error = false;
        self.busy_label = format!(
            "正在分别压缩 {} 项为 .{} ...",
            inputs.len(),
            format.default_extension()
        );
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::compress_each(&inputs, None, format, &opts, &cancel, Some(&cb)) {
                Ok(reps) => {
                    let last = reps.last().map(|r| r.output_path.clone());
                    let msg = format!(
                        "已完成批量分别压缩：共生成 {} 个 .{} 归档",
                        reps.len(),
                        format.default_extension()
                    );
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: msg,
                        result_path: last,
                        reveal_file: true,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    /// Concurrently extract multiple archives into independent same-named subfolders.
    pub(crate) fn run_extract_each_with(
        &mut self,
        archives: Vec<PathBuf>,
        output_dir: Option<PathBuf>,
    ) {
        if archives.is_empty() {
            return;
        }
        self.busy = true;
        self.progress = None;
        self.status_is_error = false;
        self.busy_label = format!("正在并发解压 {} 个归档到各自目录...", archives.len());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let opts = ExtractOptions {
            overwrite: true,
            overwrite_policy: self.conflict_policy(),
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.vault_auto_try(),
            encoding: self.encoding,
            security: self.config.security.clone(),
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::extract_each_concurrent(
                &archives,
                output_dir.as_deref(),
                &opts,
                0,
                &cancel,
                Some(&cb),
            ) {
                Ok(rep) => {
                    let total_files: usize = rep.reports.iter().map(|r| r.extracted_files).sum();
                    let result_dir = rep
                        .reports
                        .last()
                        .map(|r| r.output_dir.clone())
                        .or(output_dir)
                        .or_else(|| {
                            archives
                                .first()
                                .and_then(|p| p.parent().map(|x| x.to_path_buf()))
                        });
                    let error_details = rep
                        .failures
                        .iter()
                        .map(|f| {
                            format!(
                                "{}: {}",
                                f.input
                                    .file_name()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| f.input.display().to_string()),
                                f.error
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    let _ = tx.send(WorkerMsg::BatchExtractFinished {
                        ok: rep.succeeded(),
                        failed: rep.failed(),
                        total_files,
                        cancelled: rep.cancelled,
                        error_details,
                        result_dir,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    /// Run batch format conversion with the form settings on a background thread pool.
    pub(crate) fn run_batch_convert(&mut self, form: BatchConvertDialogState) {
        if form.sources.is_empty() {
            return;
        }
        let target = form.target;
        let ext = target.default_extension();
        self.busy = true;
        self.progress = None;
        self.status_is_error = false;
        self.busy_label = format!(
            "正在批量转换为 .{}（{} 个压缩包，并发 {}）...",
            ext,
            form.sources.len(),
            form.jobs
        );
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let ex_opts = ExtractOptions {
            overwrite: true,
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.vault_auto_try(),
            encoding: form.encoding,
            security: self.config.security.clone(),
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };
        let cp_opts = CompressOptions {
            format: Some(target),
            preset: form.preset,
            smart_store: true,
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };
        let pwd_mode = match form.pwd_mode_idx {
            1 => hyperzip_core::ConvertPasswordMode::KeepSource,
            2 => hyperzip_core::ConvertPasswordMode::Fixed(form.custom_password.clone()),
            _ => hyperzip_core::ConvertPasswordMode::None,
        };
        let trimmed_dir = form.output_dir.trim();
        let output_dir = if trimmed_dir.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed_dir))
        };

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::convert_batch_concurrent(
                &form.sources,
                output_dir.as_deref(),
                target,
                &ex_opts,
                &cp_opts,
                &pwd_mode,
                form.jobs,
                &cancel,
                Some(&cb),
            ) {
                Ok(rep) => {
                    let result_dir = rep
                        .reports
                        .last()
                        .and_then(|r| r.output_path.parent().map(|p| p.to_path_buf()))
                        .or_else(|| {
                            form.sources
                                .first()
                                .and_then(|p| p.parent().map(|x| x.to_path_buf()))
                        });
                    let error_details = rep
                        .failures
                        .iter()
                        .map(|f| {
                            format!(
                                "{}: {}",
                                f.input
                                    .file_name()
                                    .map(|s| s.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| f.input.display().to_string()),
                                f.error
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    let _ = tx.send(WorkerMsg::BatchConvertFinished {
                        ok: rep.succeeded(),
                        failed: rep.failed(),
                        cancelled: rep.cancelled,
                        error_details,
                        result_dir,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }
    /// `.rpm`, `.cpio`, `.lzh`). Extracts the original archive to a temp dir, then re-compresses
    /// it (plus any optional extra files) into a writable `.7z` or `.zip` placed next to the
    /// original. The original read-only archive is preserved; the new writable archive is opened
    /// automatically when done.
    pub(crate) fn run_repack_to(
        &mut self,
        target_format: hyperzip_core::ArchiveFormat,
        extra_inputs: Vec<PathBuf>,
    ) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let ext = match target_format {
            hyperzip_core::ArchiveFormat::SevenZ => "7z",
            hyperzip_core::ArchiveFormat::Zip => "zip",
            _ => "zip",
        };
        let new_path = compute_unique_archive_path(&archive_path, ext);

        let lang = self.config.language;
        let extract_opts = ExtractOptions {
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.vault_auto_try(),
            encoding: self.encoding,
            security: self.config.security.clone(),
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };
        let compress_opts = CompressOptions {
            format: Some(target_format),
            preset: self.comp_preset,
            codec: self.comp_codec,
            level: Some(self.comp_level),
            dict_size_mb: Some(self.repack_dict_mb),
            block_size_mb: Some(16),
            smart_store: self.comp_smart_store,
            solid_type_cluster: self.comp_solid_cluster,
            threads: None,
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };

        self.busy = true;
        self.status_is_error = false;
        self.status_message = crate::ui::i18n::tr(
            self.config.language,
            crate::ui::i18n::Msg::ReadOnlyRepackStarted,
        )
        .to_string();
        self.busy_label = format!("{} -> {}", archive_path.display(), new_path.display());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            // 1. Extract original read-only archive into a unique temp directory
            let tmp_root = std::env::temp_dir().join(format!(
                "hyperzip-repack-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            if let Err(e) =
                HyperEngine::extract(&archive_path, &tmp_root, &extract_opts, &cancel, Some(&cb))
            {
                let _ = std::fs::remove_dir_all(&tmp_root);
                let _ = tx.send(WorkerMsg::Error(e.to_string()));
                return;
            }

            // 2. Build the input list: temp extraction root + any extra dropped files
            let mut inputs: Vec<PathBuf> = Vec::new();
            if tmp_root.exists() {
                inputs.push(tmp_root.clone());
            }
            for p in &extra_inputs {
                if p.exists() {
                    inputs.push(p.clone());
                }
            }
            if inputs.is_empty() {
                let _ = std::fs::remove_dir_all(&tmp_root);
                let _ = tx.send(WorkerMsg::Error(
                    crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ReadOnlyRepackFailed)
                        .to_string(),
                ));
                return;
            }

            // 3. Compress into the new writable archive next to the original
            let result =
                HyperEngine::compress(&new_path, &inputs, &compress_opts, &cancel, Some(&cb));
            // The temporary extraction root is no longer needed either way.
            let _ = std::fs::remove_dir_all(&tmp_root);
            match result {
                Ok(rep) => {
                    let result_file = rep
                        .volumes
                        .first()
                        .cloned()
                        .unwrap_or_else(|| rep.output_path.clone());
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: format!(
                            "{}: {} ({})",
                            crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ReadOnlyRepackDone),
                            result_file.display(),
                            fmt_bytes(rep.archive_bytes),
                        ),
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

    pub(super) fn par2_matches_current(&self, par2_path: &Path) -> bool {
        let Some(cur) = self.current_path.as_ref() else {
            return false;
        };
        let cur_s = cur.to_string_lossy().to_lowercase();
        let p_s = par2_path.to_string_lossy().to_lowercase();
        p_s.starts_with(&format!("{cur_s}.")) && p_s.ends_with(".par2")
    }
}
