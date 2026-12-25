use super::*;

impl HyperZipApp {
    pub(super) fn render_conflict_dialog(&mut self, ctx: &Context) {
        let Some(pending) = self.pending_conflict.clone() else {
            self.dialog = ActiveDialog::None;
            return;
        };
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let mut chosen: Option<hyperzip_core::config::ExtractConflictPolicy> = None;
        let mut cancel = false;
        let modal_w = theme::modal_width(ctx, 640.0);
        theme::modal_shell(ctx, "hz_dialog_conflict", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(
                ui,
                &pal,
                tr(lang, Msg::ConflictTitle),
                tr(lang, Msg::BtnClose),
            ) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.label(
                tr(lang, Msg::ConflictListPrompt)
                    .replace("{dir}", &pending.dest.display().to_string())
                    .replace("{count}", &pending.count.to_string()),
            );
            if !pending.conflicts.is_empty() {
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for p in &pending.conflicts {
                            ui.label(RichText::new(format!("• {p}")).small());
                        }
                        if pending.count > pending.conflicts.len() {
                            ui.label(
                                RichText::new(tr(lang, Msg::ConflictMoreFiles).replace(
                                    "{count}",
                                    &(pending.count - pending.conflicts.len()).to_string(),
                                ))
                                .small()
                                .weak(),
                            );
                        }
                    });
            }
            ui.add_space(6.0);
            ui.checkbox(
                &mut self.conflict_remember,
                tr(lang, Msg::CheckboxRememberChoice),
            );
            ui.add_space(6.0);
            theme::modal_actions(ui, |ui| {
                use hyperzip_core::config::ExtractConflictPolicy as Policy;
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnAutoRename)).primary(),
                )
                .clicked()
                {
                    chosen = Some(Policy::AutoRename);
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSkipExisting))).clicked() {
                    chosen = Some(Policy::Skip);
                }
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnOverwriteExisting)),
                )
                .clicked()
                {
                    chosen = Some(Policy::Overwrite);
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancelExtract))).clicked()
                {
                    cancel = true;
                }
            });
        });

        if cancel {
            self.pending_conflict = None;
            self.dialog = ActiveDialog::None;
            self.status_message = tr(lang, Msg::ExtractCancelled).to_string();
            self.status_is_error = false;
            return;
        }
        if let Some(policy) = chosen {
            use hyperzip_core::config::ExtractConflictPolicy as Policy;
            if self.conflict_remember {
                self.config.extract_conflict_policy = policy;
                let _ = self.config.save();
            }
            let overwrite = match policy {
                Policy::Overwrite => OverwritePolicy::Overwrite,
                Policy::Skip => OverwritePolicy::Skip,
                Policy::AutoRename => OverwritePolicy::AutoRename,
                Policy::Ask => OverwritePolicy::AutoRename,
            };
            self.pending_conflict = None;
            self.dialog = ActiveDialog::None;
            if pending.to_queue {
                if let Some(mut opts) = pending.extract_opts {
                    opts.overwrite_policy = overwrite;
                    let name = pending
                        .archive_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| pending.archive_path.display().to_string());
                    self.enqueue(QueueOp::Extract {
                        archive_path: pending.archive_path,
                        dest: pending.dest,
                        opts,
                    });
                    self.queue_panel_open = true;
                    self.status_message =
                        tr(self.config.language, Msg::EnqueueExtractDone).replace("{name}", &name);
                    self.status_is_error = false;
                }
            } else {
                self.spawn_extract_with(
                    pending.archive_path,
                    pending.dest,
                    pending.smart,
                    pending.selected_entries,
                    overwrite,
                );
            }
        }
    }

    /// Modal shown when a split-volume archive cannot be fully discovered because a part
    /// is missing from the expected location. Offers to relocate the missing file via a
    /// native file picker and copy it next to the first volume, then retry the operation.
    pub(super) fn render_missing_volume_dialog(&mut self, ctx: &Context) {
        let Some((archive, missing_name)) = self.pending_missing_volume.clone() else {
            self.dialog = ActiveDialog::None;
            return;
        };
        let mut header_close = false;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let modal_w = theme::modal_width(ctx, 520.0);
        theme::modal_shell(ctx, "hz_dialog_missing_volume", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(
                ui,
                &pal,
                tr(lang, Msg::MissingVolumeTitle),
                tr(lang, Msg::BtnClose),
            ) {
                header_close = true;
            }
            ui.add_space(8.0);
            ui.label(
                tr(lang, Msg::MissingVolumePrompt)
                    .replace("{archive}", &archive.display().to_string())
                    .replace("{name}", &missing_name),
            );
            ui.add_space(8.0);
            ui.add_space(6.0);
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnRelocateVolume)).primary(),
                )
                .clicked()
                {
                    self.dialog = ActiveDialog::None;
                    self.relocate_missing_volume(&archive, &missing_name);
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                    self.pending_missing_volume = None;
                    self.dialog = ActiveDialog::None;
                }
            });
        });
        if header_close {
            self.pending_missing_volume = None;
            self.dialog = ActiveDialog::None;
        }
    }

    pub(super) fn render_diff_dialog(&mut self, ctx: &Context) {
        let mut close_clicked = false;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let modal_w = theme::modal_width(ctx, 860.0);
        theme::modal_shell(ctx, "hz_dialog_diff", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(ui, &pal, tr(lang, Msg::DiffTitle), tr(lang, Msg::BtnClose)) {
                close_clicked = true;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(tr(lang, Msg::DiffBaseLabel));
                ui.add(
                    theme::text_input(&mut self.diff_base)
                        .desired_width(380.0)
                        .hint_text(tr(lang, Msg::DiffHint)),
                );
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter(
                            tr(lang, Msg::FilterArchives),
                            hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                        )
                        .pick_file()
                    {
                        self.diff_base = p.to_string_lossy().into_owned();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(tr(lang, Msg::DiffTargetLabel));
                ui.add(
                    theme::text_input(&mut self.diff_target)
                        .desired_width(380.0)
                        .hint_text(tr(lang, Msg::DiffHint)),
                );
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter(
                            tr(lang, Msg::FilterArchives),
                            hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                        )
                        .pick_file()
                    {
                        self.diff_target = p.to_string_lossy().into_owned();
                    }
                }
                if let Some(cur) = self.current_path.clone() {
                    if theme::btn(
                        ui,
                        &pal,
                        theme::Btn::new(tr(lang, Msg::BtnUseCurrentArchive)),
                    )
                    .on_hover_text(tr(lang, Msg::UseCurrentArchiveTip))
                    .clicked()
                    {
                        self.diff_target = cur.to_string_lossy().into_owned();
                    }
                }
            });

            ui.horizontal(|ui| {
                ui.label(tr(lang, Msg::DiffBasePasswordLabel));
                ui.add(
                    theme::text_input(&mut self.diff_base_password)
                        .password(true)
                        .desired_width(220.0)
                        .hint_text(tr(lang, Msg::DiffPasswordFallbackHint)),
                );
                ui.label(tr(lang, Msg::DiffTargetPasswordLabel));
                ui.add(
                    theme::text_input(&mut self.diff_target_password)
                        .password(true)
                        .desired_width(220.0)
                        .hint_text(tr(lang, Msg::DiffPasswordFallbackHint)),
                );
            });
            ui.checkbox(
                &mut self.diff_include_identical,
                tr(lang, Msg::DiffIncludeIdentical),
            );

            ui.horizontal(|ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnStartDiff))
                        .primary()
                        .enabled(!self.busy),
                )
                .clicked()
                {
                    self.run_diff();
                }
                if self.busy {
                    ui.spinner();
                }
            });

            if !self.diff_status.is_empty() {
                ui.label(RichText::new(&self.diff_status).weak());
            }

            if let Some(rep) = self.diff_report.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        pal.ok,
                        tr(lang, Msg::DiffAdded).replace("{count}", &rep.added_count.to_string()),
                    );
                    ui.colored_label(
                        pal.warn,
                        tr(lang, Msg::DiffModified).replace(
                            "{count}",
                            &(rep.modified_count + rep.size_changed_count).to_string(),
                        ),
                    );
                    ui.colored_label(
                        pal.danger,
                        tr(lang, Msg::DiffRemoved)
                            .replace("{count}", &rep.removed_count.to_string()),
                    );
                    ui.label(
                        tr(lang, Msg::DiffUnchanged)
                            .replace("{count}", &rep.identical_count.to_string()),
                    );
                    ui.label(
                        tr(lang, Msg::DiffAddedBytes)
                            .replace("{added}", &fmt_bytes(rep.added_bytes))
                            .replace("{reused}", &fmt_bytes(rep.identical_bytes)),
                    );
                });

                let patchable = rep.added_count + rep.modified_count + rep.size_changed_count > 0;
                if patchable {
                    ui.horizontal(|ui| {
                        if theme::btn(
                            ui,
                            &pal,
                            theme::Btn::new(tr(lang, Msg::BtnGeneratePatch))
                                .primary()
                                .enabled(!self.busy),
                        )
                        .clicked()
                        {
                            let mut dlg = rfd::FileDialog::new().set_file_name("patch.zip");
                            for (name, exts) in
                                hyperzip_core::types::ArchiveFormat::save_dialog_formats()
                            {
                                dlg = dlg.add_filter(*name, exts);
                            }
                            if let Some(out) = dlg.save_file() {
                                self.run_build_patch(out);
                            }
                        }
                        ui.label(RichText::new(tr(lang, Msg::PatchHint)).small().weak());
                    });
                }

                egui::ScrollArea::both().max_height(300.0).show(ui, |ui| {
                    egui::Grid::new("diff_report_grid")
                        .striped(true)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            ui.strong(tr(lang, Msg::DiffColStatus));
                            ui.strong(tr(lang, Msg::DiffColPath));
                            ui.strong(tr(lang, Msg::DiffColBaseSize));
                            ui.strong(tr(lang, Msg::DiffColTargetSize));
                            ui.end_row();
                            for e in &rep.entries {
                                let (label, color) = match e.kind {
                                    DiffKind::Added => (tr(lang, Msg::DiffStatusAdded), pal.ok),
                                    DiffKind::Removed => {
                                        (tr(lang, Msg::DiffStatusRemoved), pal.danger)
                                    }
                                    DiffKind::Modified => {
                                        (tr(lang, Msg::DiffStatusModified), pal.warn)
                                    }
                                    DiffKind::SizeChanged => {
                                        (tr(lang, Msg::DiffStatusSizeChanged), pal.warn)
                                    }
                                    DiffKind::Identical => {
                                        (tr(lang, Msg::DiffStatusUnchanged), pal.text_muted)
                                    }
                                };
                                ui.colored_label(color, label);
                                ui.label(&e.path);
                                ui.label(
                                    e.base_size
                                        .map(fmt_bytes)
                                        .unwrap_or_else(|| "—".to_string()),
                                );
                                ui.label(
                                    e.target_size
                                        .map(fmt_bytes)
                                        .unwrap_or_else(|| "—".to_string()),
                                );
                                ui.end_row();
                            }
                        });
                });
            }
            ui.add_space(6.0);
        });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }
}
