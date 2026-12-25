use super::*;

impl HyperZipApp {
    pub(super) fn render_main_workspace(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) {
        // ======================== MAIN WORKSPACE ========================
        egui::CentralPanel::default()
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .fill(pal.bg)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 4,
                        bottom: 10,
                    }),
            )
            .show(ctx, |ui| {
                // The health dashboard belongs to the archive view: it is shown
                // for every successfully opened archive (running / finished /
                // stopped / not started) and never on the welcome home page.
                if self.archive_info.is_some() && !self.entries.is_empty() {
                    self.render_health_strip(ui);
                    ui.add_space(6.0);
                }

                if self.entries.is_empty() {
                    if self.busy {
                        let avail = ui.available_size();
                        ui.allocate_ui_with_layout(
                            avail,
                            egui::Layout::centered_and_justified(egui::Direction::TopDown),
                            |ui| {
                                ui.vertical_centered(|ui| {
                                    ui.spinner();
                                    ui.add_space(10.0);
                                    let label = if self.busy_label.is_empty() {
                                        tr(lang, Msg::ParsingArchive).to_string()
                                    } else {
                                        self.busy_label.clone()
                                    };
                                    ui.label(RichText::new(label).size(13.0).color(pal.text_muted));
                                });
                            },
                        );
                    } else {
                        self.render_empty_state(ui, pal, lang);
                    }
                    return;
                }

                let card_frame = egui::Frame::NONE
                    .fill(pal.surface)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                    .corner_radius(egui::CornerRadius::same(pal.radius_lg))
                    .inner_margin(egui::Margin::symmetric(12, 10));
                card_frame.show(ui, |ui| {
                    if let Some(ref info) = self.archive_info {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(info.format.display_name())
                                    .strong()
                                    .color(pal.text),
                            );
                            ui.label(
                                RichText::new(
                                    tr(lang, Msg::EntryCountLine)
                                        .replace("{cur}", &self.filtered_indices.len().to_string())
                                        .replace("{total}", &info.entry_count.to_string())
                                        .replace("{orig}", &fmt_bytes(info.total_uncompressed))
                                        .replace("{arch}", &fmt_bytes(info.archive_size)),
                                )
                                .color(pal.text_muted),
                            );
                            if info.has_encrypted_entries {
                                ui.colored_label(pal.accent, tr(lang, Msg::AesEncrypted));
                            }
                            if info.is_split {
                                ui.colored_label(
                                    pal.accent,
                                    tr(lang, Msg::VolumeLabel)
                                        .replace("{count}", &info.volume_count.to_string()),
                                );
                            }
                            if info.has_recovery_record {
                                ui.colored_label(pal.ok, tr(lang, Msg::HasRecoveryRecord));
                            }
                            if let Some(ref c) = info.comment {
                                ui.label(
                                    RichText::new(tr(lang, Msg::ArchiveComment).replace("{c}", c))
                                        .color(pal.text_subtle),
                                );
                            }
                            // ZIP 注释走 O(1) EOCD 原地更新；7z/TAR 不支持通用注释编辑。
                            let cur_comment = info.comment.clone().unwrap_or_default();
                            let comment_editable =
                                info.format == hyperzip_core::ArchiveFormat::Zip && !self.busy;
                            if comment_editable
                                && theme::opts_button(
                                    ui,
                                    pal,
                                    Some(tr(lang, Msg::BtnEditComment)),
                                    None,
                                    false,
                                    true,
                                    20.0,
                                    11.0,
                                    8.0,
                                )
                                .on_hover_text(tr(lang, Msg::BtnEditCommentTip))
                                .clicked()
                            {
                                self.prompt_modal = Some(PromptState {
                                    title: tr(lang, Msg::LabelArchiveComment).to_string(),
                                    label: tr(lang, Msg::EditArchiveCommentLabel).to_string(),
                                    value: cur_comment,
                                    action: PromptAction::EditArchiveComment,
                                });
                            }
                        });
                        theme::settings_divider(ui, pal);
                    }

                    // Read-only archive banner (e.g. .rar / .cab / .iso)
                    if let Some(ref info) = self.archive_info {
                        if info.format.is_readonly_container() {
                            egui::Frame::NONE
                                .fill(theme::with_alpha(pal.warn, 0.10))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    theme::with_alpha(pal.warn, 0.35),
                                ))
                                .inner_margin(egui::Margin::symmetric(12, 9))
                                .corner_radius(egui::CornerRadius::same(pal.radius))
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(tr(lang, Msg::ReadOnlyBannerTitle))
                                                .strong()
                                                .color(pal.warn),
                                        );
                                        ui.label(
                                            RichText::new(tr(lang, Msg::ReadOnlyBannerDesc))
                                                .color(pal.text),
                                        );
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(tr(lang, Msg::ReadOnlyBannerHint))
                                                .color(pal.text_muted),
                                        );
                                        if theme::btn(
                                            ui,
                                            pal,
                                            theme::Btn::new(tr(lang, Msg::BtnRepackTo7z)).small(),
                                        )
                                        .clicked()
                                        {
                                            self.run_repack_to(
                                                hyperzip_core::ArchiveFormat::SevenZ,
                                                Vec::new(),
                                            );
                                        }
                                        if theme::btn(
                                            ui,
                                            pal,
                                            theme::Btn::new(tr(lang, Msg::BtnRepackToZip)).small(),
                                        )
                                        .clicked()
                                        {
                                            self.run_repack_to(
                                                hyperzip_core::ArchiveFormat::Zip,
                                                Vec::new(),
                                            );
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    }

                    self.render_archive_toolbar(ui, pal, lang);
                    // 筛选进度条以叠加层绘制在表格顶部，而不是占用布局空间：
                    // 若在此处 allocate 一条进度条，每次防抖筛选开始/结束时
                    // 表格都会被顶下去再弹回来，输入时看起来就是列表“闪一下”。
                    let progress_rect = if self.filter_progress {
                        Some(egui::Rect::from_min_size(
                            egui::pos2(ui.max_rect().left(), ui.cursor().top()),
                            egui::vec2(ui.available_width(), 2.0),
                        ))
                    } else {
                        None
                    };
                    self.render_virtual_entry_table(ctx, ui);
                    if let Some(rect) = progress_rect {
                        let painter = ui.painter();
                        painter.rect_filled(rect, 1.0, pal.border);
                        let t = ui.ctx().input(|i| i.time).fract() as f32;
                        let seg_w = (rect.width() * 0.28).max(40.0);
                        let x = rect.left() + (rect.width() + seg_w) * t - seg_w;
                        let seg = egui::Rect::from_min_max(
                            egui::pos2(x.clamp(rect.left(), rect.right()), rect.top()),
                            egui::pos2((x + seg_w).clamp(rect.left(), rect.right()), rect.bottom()),
                        );
                        if seg.width() > 0.5 {
                            painter.rect_filled(seg, 1.0, pal.accent);
                        }
                    }
                });
            });
    }
}
