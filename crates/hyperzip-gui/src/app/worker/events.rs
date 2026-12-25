use super::*;

impl HyperZipApp {
    pub(crate) fn poll_worker_messages(&mut self, ctx: &Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::PreviewLoaded {
                    seq,
                    entry_idx,
                    path,
                    size,
                    result,
                } => {
                    if seq != self.preview_seq {
                        continue;
                    }
                    self.preview_loading = false;
                    self.preview_content = Some(match result {
                        Ok(bytes) => build_preview(ctx, &path, &bytes, size),
                        Err(e) => PreviewContent::Error(e),
                    });
                    self.preview_entry_idx = Some(entry_idx);
                    self.show_preview = true;
                    ctx.request_repaint();
                }
                WorkerMsg::Progress(ev) => {
                    self.taskbar
                        .set_progress(ev.processed_bytes, ev.total_bytes.max(1));
                    self.progress = Some(ev);
                }
                WorkerMsg::ArchiveLoaded {
                    info,
                    entries,
                    name_lower,
                    risk_report,
                } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    // If the user successfully unlocked an encrypted archive with a typed
                    // password and opted to remember it, persist it to the DPAPI vault so
                    // future opens are silent.
                    if info.has_encrypted_entries
                        && self.remember_session_password
                        && !self.session_password.is_empty()
                    {
                        if let Ok(mut v) = PasswordVault::open_default() {
                            let label = info
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("archive")
                                .to_string();
                            let _ = v.add(label, &self.session_password);
                            self.vault_entries = v.list();
                        }
                        self.remember_session_password = false;
                        self.status_message = crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::PwdRemembered,
                        )
                        .to_string();
                    } else {
                        self.status_message = crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::ArchiveOpened,
                        )
                        .replace("{format}", info.format.display_name())
                        .replace("{count}", &entries.len().to_string())
                        .replace("{enc}", &info.detected_encoding.to_string());
                    }
                    self.status_is_error = false;
                    self.archive_info = Some(info);
                    self.entries = entries;
                    self.entry_name_lower = name_lower;
                    self.filtered_indices.clear();
                    self.selected_indices.clear();
                    self.last_selected_row = None;
                    self.drag_select.active = false;
                    self.close_preview();
                    let entries = self.entries.clone();
                    self.current_dir = self
                        .dir_restore
                        .take()
                        .map(|dir| resolve_restore_dir(&dir, &entries))
                        .unwrap_or_default();
                    let open_panel = risk_report.critical_count > 0;
                    self.risk_report = Some(risk_report);
                    self.risk_panel_open = open_panel;
                    self.rebuild_filter_and_sort();
                    if self.config.auto_health_check {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::FilterSortDone { seq, indices } => {
                    if seq == self.filter_seq {
                        self.filtered_indices = indices;
                        self.filter_pending = false;
                        self.filter_progress = false;
                    }
                }
                WorkerMsg::EntriesRedecoded {
                    entries,
                    name_lower,
                    risk_report,
                    detected,
                } => {
                    self.entries = entries;
                    self.entry_name_lower = name_lower;
                    self.selected_indices.clear();
                    self.last_selected_row = None;
                    self.drag_select.active = false;
                    self.close_preview();
                    if let Some(ref mut info) = self.archive_info {
                        info.detected_encoding = detected.clone();
                    }
                    self.risk_report = Some(risk_report);
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::SwitchedEncoding,
                    )
                    .replace("{enc}", &detected.to_string())
                    .replace("{count}", &self.entries.len().to_string());
                    self.status_is_error = false;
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
                    let mut status_msg = message;
                    if self.remember_session_password && !self.session_password.is_empty() {
                        if let Ok(mut v) = PasswordVault::open_default() {
                            let label = self
                                .current_path
                                .as_ref()
                                .or_else(|| {
                                    self.quick_task
                                        .as_ref()
                                        .and_then(|qt| qt.source_paths.first())
                                })
                                .and_then(|p| p.file_name())
                                .and_then(|n| n.to_str())
                                .unwrap_or("archive")
                                .to_string();
                            let _ = v.add(label, &self.session_password);
                            self.vault_entries = v.list();
                            status_msg.push_str(crate::ui::i18n::tr(
                                self.config.language,
                                crate::ui::i18n::Msg::PwdRememberedSuffix,
                            ));
                        }
                        self.remember_session_password = false;
                    }
                    self.status_message = status_msg;
                    self.status_is_error = false;
                    let mut next_batch: Option<(PathBuf, PathBuf, bool)> = None;
                    if let Some(ref mut qt) = self.quick_task {
                        let is_extract_batch = matches!(
                            qt.kind,
                            QuickTaskKind::SmartExtract
                                | QuickTaskKind::ExtractHere
                                | QuickTaskKind::ExtractToDest
                        ) && qt.source_paths.len() > 1;
                        if is_extract_batch {
                            qt.source_paths.remove(0);
                            let next = qt.source_paths[0].clone();
                            let smart = qt.kind == QuickTaskKind::SmartExtract;
                            let next_dest = if qt.kind == QuickTaskKind::ExtractToDest {
                                qt.dest_path.clone()
                            } else {
                                next.parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .to_path_buf()
                            };
                            qt.dest_path = next_dest.clone();
                            qt.result_path = None;
                            qt.password_needed = false;
                            qt.completed_at = None;
                            next_batch = Some((next, next_dest, smart));
                        } else {
                            qt.result_path = result_path;
                            qt.reveal_file = reveal_file;
                            qt.completed_at = Some(Instant::now());
                            qt.password_needed = false;
                        }
                    }
                    if let Some((next, next_dest, smart)) = next_batch {
                        self.current_path = Some(next.clone());
                        self.run_extract_for(next, next_dest, smart, Vec::new());
                        continue;
                    }
                }
                WorkerMsg::BatchExtractFinished {
                    ok,
                    failed,
                    total_files,
                    cancelled,
                    error_details,
                    result_dir,
                } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    let lang = self.config.language;
                    use crate::ui::i18n::{tr, Msg};
                    let summary = tr(lang, Msg::BatchExtractEachDone)
                        .replace("{ok}", &ok.to_string())
                        .replace("{fail}", &failed.to_string())
                        .replace("{files}", &total_files.to_string());
                    let full = if error_details.is_empty() {
                        summary.clone()
                    } else {
                        format!("{summary}\n{error_details}")
                    };
                    if let Some(ref mut qt) = self.quick_task {
                        self.status_message = full;
                        self.status_is_error = failed > 0 || cancelled;
                        qt.completed_at = Some(Instant::now());
                        qt.result_path = result_dir;
                        qt.reveal_file = false;
                        qt.auto_close = failed == 0 && !cancelled;
                    } else {
                        self.status_message = summary;
                        self.status_is_error = ok == 0 && (failed > 0 || cancelled);
                        if failed > 0 && !error_details.is_empty() {
                            self.feedback_modal = Some(FeedbackState {
                                title: tr(lang, Msg::BatchConvertFailuresTitle).to_string(),
                                message: full,
                                is_error: ok == 0,
                            });
                        }
                    }
                }
                WorkerMsg::BatchConvertFinished {
                    ok,
                    failed,
                    cancelled,
                    error_details,
                    result_dir,
                } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.batch_convert_modal = None;
                    let lang = self.config.language;
                    use crate::ui::i18n::{tr, Msg};
                    let summary = tr(lang, Msg::BatchConvertDoneSummary)
                        .replace("{ok}", &ok.to_string())
                        .replace("{fail}", &failed.to_string());
                    self.status_message = if cancelled {
                        crate::ui::i18n::tr(lang, Msg::CancelResult).to_string()
                    } else {
                        summary.clone()
                    };
                    self.status_is_error = ok == 0 && (failed > 0 || cancelled);
                    if failed > 0 || (!error_details.is_empty() && !cancelled) {
                        let body = if error_details.is_empty() {
                            summary
                        } else {
                            format!("{summary}\n\n{error_details}")
                        };
                        self.feedback_modal = Some(FeedbackState {
                            title: tr(lang, Msg::BatchConvertFailuresTitle).to_string(),
                            message: body,
                            is_error: ok == 0,
                        });
                    }
                    if failed == 0 && !cancelled {
                        if let Some(dir) = result_dir {
                            open_in_explorer(&dir, false);
                        }
                    }
                }
                WorkerMsg::RepairDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status =
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::RepairDone)
                            .replace("{ms}", &rep.elapsed_ms.to_string())
                            .replace("{count}", &rep.recovered_entries.to_string())
                            .replace("{detail}", &fmt_bytes(rep.total_recovered_bytes))
                            .replace("{par2}", &rep.used_recovery_record.to_string());
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                    if self.current_path.as_deref() == Some(rep.source_archive.as_path()) {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::ModifyDone { archive, message } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = message;
                    self.status_is_error = false;
                    self.selected_indices.clear();
                    self.last_selected_row = None;
                    let return_dir = self.current_dir.clone();
                    self.open_archive_restoring(archive, Some(return_dir));
                }
                WorkerMsg::ModifyFailed { archive, error } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::Error);
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::DeleteFailed,
                    )
                    .replace("{err}", &error);
                    self.status_is_error = true;
                    // Keep the archive open so the user can see what happened.
                    self.current_path = Some(archive);
                }
                WorkerMsg::HashDone(h) => {
                    self.hash_results.push(h);
                }
                WorkerMsg::HashBatchDone => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    let n = self.hash_results.len();
                    self.status_message = if n == 1 {
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HashDone)
                            .to_string()
                    } else {
                        crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::HashDoneCount,
                        )
                        .replace("{count}", &n.to_string())
                    };
                    self.status_is_error = false;
                }
                WorkerMsg::HashManifestExported { path, count } => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::HashManifestExported,
                    )
                    .replace("{path}", &path.display().to_string())
                    .replace("{count}", &count.to_string());
                    self.status_is_error = false;
                }
                WorkerMsg::ExtractRootSummary(summary) => {
                    if let Some(ref mut qt) = self.quick_task {
                        if let Some(ref mut confirm) = qt.confirm_new_folder {
                            confirm.scanning = false;
                            confirm.summary = summary;
                        }
                    }
                }
                WorkerMsg::ManifestDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::ManifestDone,
                    )
                    .replace("{passed}", &rep.passed.to_string())
                    .replace("{failed}", &rep.failed.to_string());
                    self.status_is_error = rep.failed > 0;
                    self.manifest_report = Some(rep);
                }
                WorkerMsg::Par2CreateDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::Par2Created,
                    )
                    .replace("{path}", &rep.index_path.display().to_string())
                    .replace("{src}", &rep.total_slices.to_string())
                    .replace("{recovery}", &rep.recovery_slices.to_string());
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                    if self.par2_matches_current(&rep.index_path) {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::Par2VerifyDone(rep) => {
                    self.busy = false;
                    self.rec_status = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::Par2VerifyResult,
                    )
                    .replace("{complete}", &rep.complete.to_string())
                    .replace("{repairable}", &rep.repairable.to_string())
                    .replace("{done}", &rep.intact_slices.to_string())
                    .replace("{total}", &rep.total_slices.to_string());
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = !rep.complete;
                }
                WorkerMsg::Par2RepairDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status = if rep.already_complete {
                        crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::Par2AllIntact,
                        )
                        .to_string()
                    } else {
                        crate::ui::i18n::tr(
                            self.config.language,
                            crate::ui::i18n::Msg::Par2RepairDone,
                        )
                        .replace("{files}", &rep.repaired_files.to_string())
                        .replace("{shards}", &rep.reconstructed_slices.to_string())
                        .replace("{done}", &rep.verified_files.to_string())
                        .replace("{total}", &rep.total_files.to_string())
                    };
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                    if self.par2_matches_current(&rep.par2_path) {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::HealthDone { seq, report } => {
                    if seq == self.health_seq {
                        self.health_scanning = false;
                        self.health_progress = None;
                        self.health_error = None;
                        self.health_report = Some(report);
                    }
                }
                WorkerMsg::HealthProgress {
                    seq,
                    processed,
                    total,
                } => {
                    if seq == self.health_seq && self.health_scanning {
                        self.health_progress = Some((processed, total));
                    }
                }
                WorkerMsg::QuickHashDone(digest) => {
                    self.qh_running = false;
                    self.qh_error = None;
                    self.qh_result = Some(digest);
                }
                WorkerMsg::QuickHashFailed(error) => {
                    self.qh_running = false;
                    self.qh_result = None;
                    self.qh_error = Some(error);
                }
                WorkerMsg::HealthFailed { seq, error } => {
                    if seq == self.health_seq {
                        self.health_scanning = false;
                        self.health_progress = None;
                        self.health_report = None;
                        self.health_error = Some(error);
                    }
                }
                WorkerMsg::DiffDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.diff_status =
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffDone)
                            .replace("{added}", &rep.added_count.to_string())
                            .replace(
                                "{modified}",
                                &(rep.modified_count + rep.size_changed_count).to_string(),
                            )
                            .replace("{removed}", &rep.removed_count.to_string())
                            .replace("{unchanged}", &rep.identical_count.to_string());
                    self.status_message = self.diff_status.clone();
                    self.status_is_error = false;
                    self.diff_report = Some(rep);
                }
                WorkerMsg::DiffFailed(err) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.diff_status =
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffFailed)
                            .replace("{err}", &err);
                    self.status_message = self.diff_status.clone();
                    self.status_is_error = true;
                }
                WorkerMsg::PatchDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.diff_status =
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PatchDone)
                            .replace("{path}", &rep.output_path.display().to_string())
                            .replace("{detail}", &fmt_bytes(rep.archive_bytes))
                            .replace("{count}", &rep.input_files.to_string())
                            .replace("{ms}", &rep.elapsed_ms.to_string());
                    self.status_message = self.diff_status.clone();
                    self.status_is_error = false;
                }
                WorkerMsg::ClipboardCopyDone(count) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::CopiedToClipboard,
                    )
                    .replace("{count}", &count.to_string());
                    self.status_is_error = false;
                }
                WorkerMsg::ClipboardCopyFailed(err) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::ClipboardCopyFailed,
                    )
                    .replace("{err}", &err);
                    self.status_is_error = true;
                }
                WorkerMsg::Error(err) => {
                    self.busy = false;
                    self.progress = None;
                    // 与标准版一致：高压缩比 / 解压炸弹等安全拦截时，提供一次性放行重试。
                    let lower_err = err.to_ascii_lowercase();
                    let security_blocked = lower_err.contains("security")
                        || lower_err.contains("bomb")
                        || lower_err.contains("ratio");
                    if security_blocked {
                        if let Some(req) = self.pending_extract_retry.take() {
                            self.taskbar.set_state(TaskbarState::Error);
                            self.confirm_modal = Some(ConfirmState {
                                title: crate::ui::i18n::tr(
                                    self.config.language,
                                    crate::ui::i18n::Msg::SecurityAlertTitle,
                                )
                                .to_string(),
                                message: crate::ui::i18n::tr(
                                    self.config.language,
                                    crate::ui::i18n::Msg::SecurityAlertMessage,
                                )
                                .replace("{err}", &err),
                                action: ConfirmAction::SecurityBypass(Box::new(req)),
                            });
                            self.status_message = crate::ui::i18n::tr(
                                self.config.language,
                                crate::ui::i18n::Msg::OperationError,
                            )
                            .replace("{err}", &err);
                            self.status_is_error = true;
                            continue;
                        }
                    }
                    if self.entries.is_empty() {
                        self.filter_pending = false;
                        self.filter_debounce_deadline = None;
                    }
                    self.taskbar.set_state(TaskbarState::Error);
                    let is_pwd_err = err.to_ascii_lowercase().contains("password");
                    // Detect missing split-volume errors so we can offer the user a chance to
                    // relocate the missing part instead of failing outright.
                    let missing_vol = err
                        .to_ascii_lowercase()
                        .contains("missing split volume")
                        .then(|| {
                            let start = err.find('\'')? + 1;
                            let end = err[start..].find('\'')? + start;
                            let raw = &err[start..end];
                            let name = Path::new(raw)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| raw.to_string());
                            let archive = self.current_path.clone()?;
                            Some((archive, name))
                        })
                        .flatten();
                    if let Some((archive, name)) = missing_vol {
                        self.pending_missing_volume = Some((archive, name));
                        self.dialog = ActiveDialog::MissingVolumeRelocate;
                    } else if let Some(ref mut qt) = self.quick_task {
                        qt.auto_close = false;
                        qt.completed_at = None;
                        if is_pwd_err {
                            qt.password_needed = true;
                            self.password_clip_checked = false;
                            self.password_clip_hint.clear();
                        }
                    } else if is_pwd_err {
                        self.password_clip_checked = false;
                        self.password_clip_hint.clear();
                        // 与标准版一致：解锁弹窗默认勾选「成功后存入密码本」
                        self.remember_session_password = true;
                        self.dialog = ActiveDialog::PasswordPrompt;
                    }
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::OperationError,
                    )
                    .replace("{err}", &err);
                    self.status_is_error = true;
                }
                WorkerMsg::ContentSearchProgress { scanned, total } => {
                    self.content_search_scanned = scanned;
                    self.content_search_total = total;
                    // Main loop already requests repaints while `busy` is true.
                }
                WorkerMsg::ContentSearchHit(hit) => {
                    self.content_search_hits.push(hit);
                }
                WorkerMsg::ContentSearchDone => {
                    self.content_search_active = false;
                    self.content_search_done = true;
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::ContentSearchDone,
                    )
                    .replace("{hit}", &self.content_search_hits.len().to_string())
                    .replace("{scanned}", &self.content_search_scanned.to_string());
                    self.status_is_error = false;
                }
            }
        }
    }

    pub(crate) fn handle_dropped_files(&mut self, ctx: &Context) {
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
        // Case 1: user dropped a single archive file -> just open it
        if dropped.len() == 1 && hyperzip_core::ArchiveFormat::detect(&dropped[0]).is_some() {
            self.open_archive(dropped[0].clone());
            return;
        }
        // Case 2: user dropped files onto an already-opened read-only container (e.g. .rar).
        // Instead of silently opening a fresh Compress dialog, show a friendly banner explaining
        // the format is read-only and offer to repack the original with the dropped files merged in.
        let opened_is_readonly = self
            .archive_info
            .as_ref()
            .map(|i| i.format.is_readonly_container())
            .unwrap_or(false);
        if opened_is_readonly {
            self.pending_readonly_drop = Some(dropped);
            return;
        }
        // Case 3: normal behavior -> open Compress dialog with dropped files as inputs
        self.comp_output = compute_unique_archive_path_for_many(&dropped, "zip")
            .to_string_lossy()
            .into_owned();
        self.comp_inputs = dropped;
        self.dialog = ActiveDialog::Compress;
    }

    /// Native picker flow for the missing-volume relocation dialog. Lets the user choose the
    /// missing part, copies it next to the first volume under the expected name, then retries
    /// the originally attempted archive operation.
    pub(crate) fn relocate_missing_volume(&mut self, archive: &Path, missing_name: &str) {
        // Never trust the volume name parsed out of an error string: reject anything
        // that could escape the archive directory (parity with Standard `relocate_missing_volume`).
        let name = missing_name.trim();
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
            || Path::new(name).file_name().and_then(|s| s.to_str()) != Some(name)
        {
            self.pending_missing_volume = None;
            self.status_message = crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::MissingVolumeInvalidName,
            )
            .to_string();
            self.status_is_error = true;
            return;
        }
        let picked = rfd::FileDialog::new()
            .set_title(
                crate::ui::i18n::tr(
                    self.config.language,
                    crate::ui::i18n::Msg::PickMissingVolumeTitle,
                )
                .replace("{name}", missing_name),
            )
            .pick_file();
        let Some(src) = picked else {
            self.pending_missing_volume = None;
            return;
        };
        let Some(dir) = archive.parent() else {
            self.pending_missing_volume = None;
            return;
        };
        let dst = dir.join(name);
        match std::fs::copy(&src, &dst) {
            Ok(_) => {
                self.pending_missing_volume = None;
                self.status_message = crate::ui::i18n::tr(
                    self.config.language,
                    crate::ui::i18n::Msg::MissingVolumePlaced,
                )
                .replace("{name}", &dst.display().to_string());
                self.status_is_error = false;
                self.open_archive(archive.to_path_buf());
            }
            Err(e) => {
                self.pending_missing_volume = None;
                self.status_message = crate::ui::i18n::tr(
                    self.config.language,
                    crate::ui::i18n::Msg::MissingVolumeCopyFailed,
                )
                .replace("{err}", &e.to_string());
                self.status_is_error = true;
            }
        }
    }
}
