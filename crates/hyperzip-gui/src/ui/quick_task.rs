//! Compact progress window UI for Windows Explorer right-click quick actions.

use crate::app::*;
use crate::ui::i18n::{tr, Msg};
use crate::ui::theme;

impl HyperZipApp {
    pub(crate) fn render_quick_task_ui(&mut self, ctx: &Context) {
        const AUTO_CLOSE_SECS: f32 = 2.5;
        // Shell quick-action popup stays opaque for readability.
        let pal = theme::palette(&self.config, self.is_dark(), false);
        let accent = pal.accent;
        let lang = self.config.language;

        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        let mut should_close = false;
        let mut should_expand_main = false;
        let mut should_retry = false;
        let mut confirm_action: Option<bool> = None; // Some(true) = new folder, Some(false) = extract directly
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

        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(&ctx.style())
                    .fill(pal.bg)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(pal.surface)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border_strong))
                    .corner_radius(egui::CornerRadius::same(pal.radius_lg))
                    .inner_margin(egui::Margin::symmetric(18, 16))
                    .show(ui, |ui| {
                        let Some(ref mut qt) = self.quick_task else {
                            return;
                        };

                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&qt.title).strong().size(16.0).color(pal.text));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!("SIMD: {}", self.simd.best_path))
                                            .small()
                                            .weak(),
                                    );
                                },
                            );
                        });
                        ui.separator();

                        if qt.source_paths.len() == 1 {
                            ui.label(
                                tr(lang, Msg::QuickSourcePath)
                                    .replace("{path}", &qt.source_paths[0].display().to_string()),
                            );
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
                                tr(lang, Msg::QuickSourceMore)
                                    .replace("{count}", &qt.source_paths.len().to_string())
                            } else {
                                String::new()
                            };
                            ui.label(
                                tr(lang, Msg::QuickSourceList)
                                    .replace("{count}", &qt.source_paths.len().to_string())
                                    .replace("{first}", &preview_names.join("、"))
                                    .replace("{more}", &suffix),
                            );
                        }
                        ui.label(
                            tr(lang, Msg::QuickDestPath)
                                .replace("{path}", &qt.dest_path.display().to_string()),
                        );
                        ui.add_space(8.0);

                        if let Some(ref confirm) = qt.confirm_new_folder {
                            if confirm.scanning {
                                ctx.request_repaint_after(std::time::Duration::from_millis(80));
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(tr(lang, Msg::QuickCounting));
                                });
                            } else if let Some(ref s) = confirm.summary {
                                if s.top_level_count > 1 || confirm.is_desktop {
                                    let desktop_note = if confirm.is_desktop {
                                        tr(lang, Msg::DesktopNoteInline)
                                    } else {
                                        ""
                                    };
                                    ui.colored_label(
                                        pal.warn,
                                        tr(lang, Msg::QuickConfirmSummary)
                                            .replace("{total}", &s.top_level_count.to_string())
                                            .replace("{files}", &s.total_files.to_string())
                                            .replace("{dirs}", &s.total_dirs.to_string())
                                            .replace("{note}", desktop_note),
                                    );
                                } else {
                                    ui.label(
                                        tr(lang, Msg::QuickOverview)
                                            .replace("{total}", &s.top_level_count.to_string())
                                            .replace("{files}", &s.total_files.to_string())
                                            .replace("{dirs}", &s.total_dirs.to_string()),
                                    );
                                }
                            } else {
                                let desktop_note = if confirm.is_desktop {
                                    tr(lang, Msg::DesktopNoteSuffix)
                                } else {
                                    ""
                                };
                                ui.colored_label(
                                    pal.warn,
                                    tr(lang, Msg::QuickUnreadable).replace("{note}", desktop_note),
                                );
                            }

                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(
                                    tr(lang, Msg::QuickAskCreateFolder)
                                        .replace("{name}", &confirm.suggested_folder),
                                )
                                .strong(),
                            );
                            ui.add_space(10.0);

                            let recommend_new_folder = confirm.is_desktop
                                || confirm
                                    .summary
                                    .as_ref()
                                    .map(|s| s.top_level_count > 1)
                                    .unwrap_or(true);

                            ui.horizontal(|ui| {
                                let new_folder_label = if recommend_new_folder {
                                    tr(lang, Msg::QuickCreateFolderRecommended)
                                } else {
                                    tr(lang, Msg::QuickCreateFolder)
                                };
                                if theme::btn(ui, &pal, theme::Btn::new(new_folder_label).primary())
                                    .clicked()
                                {
                                    confirm_action = Some(true);
                                }
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickExtractHere)),
                                )
                                .clicked()
                                {
                                    confirm_action = Some(false);
                                }
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickExtractCancel)),
                                )
                                .clicked()
                                {
                                    should_close = true;
                                }
                            });
                        } else if self.busy {
                            if let Some(ref p) = self.progress {
                                let vol_hint = if p.total_volumes > 1 && p.current_volume > 0 {
                                    tr(lang, Msg::VolumeReading)
                                        .replace("{cur}", &p.current_volume.to_string())
                                        .replace("{total}", &p.total_volumes.to_string())
                                } else {
                                    String::new()
                                };
                                ui.add(
                                    egui::ProgressBar::new((p.percent / 100.0).clamp(0.0, 1.0))
                                        .fill(accent)
                                        .corner_radius(egui::CornerRadius::same(pal.radius_xs))
                                        .show_percentage()
                                        .text(
                                            tr(lang, Msg::QuickProgressLine)
                                                .replace("{pct}", &format!("{:.1}", p.percent))
                                                .replace(
                                                    "{mbps}",
                                                    &format!(
                                                        "{:.1}",
                                                        p.speed_bytes_per_sec / (1024.0 * 1024.0)
                                                    ),
                                                )
                                                .replace("{done}", &p.processed_entries.to_string())
                                                .replace("{total}", &p.total_entries.to_string())
                                                .replace("{extra}", &vol_hint),
                                        ),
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
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickExtractCancel)),
                                )
                                .clicked()
                                {
                                    self.cancel_token.cancel();
                                }
                            });
                        } else if qt.password_needed {
                            if !self.password_clip_checked {
                                self.password_clip_checked = true;
                                self.password_clip_hint.clear();
                                if self.session_password.is_empty() {
                                    if let Some(clip) = clipboard_read_password() {
                                        if looks_like_password(&clip) {
                                            self.password_clip_hint =
                                                tr(lang, Msg::PwdClipboardRecognized)
                                                    .replace("{preview}", &preview_clip(&clip));
                                            self.session_password = clip;
                                        } else {
                                            self.password_clip_hint =
                                                tr(lang, Msg::PwdClipboardHint).to_string();
                                        }
                                    }
                                }
                            }
                            ui.colored_label(pal.warn, tr(lang, Msg::QuickEncryptedPrompt));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let resp = ui.add(
                                    theme::text_input(&mut self.session_password)
                                        .password(!self.show_session_password)
                                        .hint_text(tr(lang, Msg::QuickPwdHint))
                                        .desired_width(230.0),
                                );
                                ui.toggle_value(
                                    &mut self.show_session_password,
                                    tr(lang, Msg::BtnShow),
                                )
                                .on_hover_text(
                                    if self.show_session_password {
                                        tr(lang, Msg::BtnHidePassword)
                                    } else {
                                        tr(lang, Msg::BtnShowPassword)
                                    },
                                );
                                let enter =
                                    resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickUnlockContinue)).primary(),
                                )
                                .clicked()
                                    || enter
                                {
                                    should_retry = true;
                                }
                                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::QuickClose)))
                                    .clicked()
                                {
                                    should_close = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::BtnPasteClipboardPassword)),
                                )
                                .clicked()
                                {
                                    if let Some(clip) = clipboard_read_password() {
                                        self.session_password = clip.clone();
                                        self.password_clip_hint = tr(lang, Msg::PwdClipboardPasted)
                                            .replace("{preview}", &preview_clip(&clip));
                                    } else {
                                        self.password_clip_hint =
                                            tr(lang, Msg::PwdClipboardEmpty).to_string();
                                    }
                                }
                                if !self.password_clip_hint.is_empty() {
                                    ui.label(
                                        RichText::new(&self.password_clip_hint).small().weak(),
                                    );
                                }
                            });
                            ui.add_space(4.0);
                            ui.checkbox(
                                &mut self.remember_session_password,
                                tr(lang, Msg::QuickRememberPwd),
                            )
                            .on_hover_text(tr(lang, Msg::PwdSaveToVaultTip));
                        } else if self.status_is_error {
                            ui.colored_label(pal.danger, &self.status_message);
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickRetry)).primary(),
                                )
                                .clicked()
                                {
                                    should_retry = true;
                                }
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickOpenMain)),
                                )
                                .clicked()
                                {
                                    should_expand_main = true;
                                }
                                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::QuickClose)))
                                    .clicked()
                                {
                                    should_close = true;
                                }
                            });
                        } else {
                            ui.colored_label(pal.ok, &self.status_message);
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if let Some(ref res_path) = qt.result_path {
                                    let btn_text = if qt.reveal_file {
                                        tr(lang, Msg::QuickRevealInExplorer)
                                    } else {
                                        tr(lang, Msg::QuickOpenOutput)
                                    };
                                    if theme::btn(ui, &pal, theme::Btn::new(btn_text).primary())
                                        .clicked()
                                    {
                                        qt.auto_close = false;
                                        open_location = Some((res_path.clone(), qt.reveal_file));
                                    }
                                }
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::QuickOpenMain)),
                                )
                                .clicked()
                                {
                                    should_expand_main = true;
                                }
                                if qt.auto_close {
                                    let rem = qt
                                        .completed_at
                                        .map(|t| {
                                            (AUTO_CLOSE_SECS - t.elapsed().as_secs_f32()).max(0.0)
                                        })
                                        .unwrap_or(0.0);
                                    let keep_label = tr(lang, Msg::QuickKeepWindow)
                                        .replace("{sec}", &format!("{rem:.1}"));
                                    if theme::btn(ui, &pal, theme::Btn::new(&keep_label)).clicked()
                                    {
                                        qt.auto_close = false;
                                    }
                                }
                                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::QuickClose)))
                                    .clicked()
                                {
                                    should_close = true;
                                }
                            });
                        }
                    });
            });

        if let Some((path, reveal)) = open_location {
            open_in_explorer(&path, reveal);
        }

        if let Some(use_new_folder) = confirm_action {
            let start_params = self.quick_task.as_mut().and_then(|qt| {
                let confirm = qt.confirm_new_folder.take()?;
                if use_new_folder {
                    qt.dest_path = qt.dest_path.join(&confirm.suggested_folder);
                }
                let src = qt.source_paths.first()?.clone();
                let dst = qt.dest_path.clone();
                Some((src, dst))
            });
            if let Some((src, dst)) = start_params {
                self.run_extract_for(src, dst, false, Vec::new());
            }
        }

        if should_retry {
            self.password_clip_checked = false;
            self.password_clip_hint.clear();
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
                    QuickTaskKind::ExtractEach => {
                        self.run_extract_each_with(srcs, None);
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
                | QuickTaskKind::ExtractToDest
                | QuickTaskKind::ExtractEach => qt.source_paths.first().cloned(),
                QuickTaskKind::QuickAddZip | QuickTaskKind::QuickAdd7z => qt.result_path.clone(),
            });
            self.quick_task = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                tr(self.config.language, Msg::LaunchTitleGeneric).to_string(),
            ));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                800.0, 520.0,
            )));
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
}
