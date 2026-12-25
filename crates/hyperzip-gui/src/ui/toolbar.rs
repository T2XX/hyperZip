use super::*;

impl HyperZipApp {
    pub(super) fn render_archive_toolbar(
        &mut self,
        ui: &mut Ui,
        pal: &theme::Palette,
        lang: Language,
    ) {
        let has_archive = self.current_path.is_some() && !self.entries.is_empty();
        if !has_archive {
            return;
        }
        let dir = self.current_dir.clone();
        let root_label = self
            .current_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr(lang, Msg::ArchiveFallbackName).to_string());
        ui.horizontal(|ui| {
            if !dir.is_empty()
                && theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnUpLevel)).small()).clicked()
            {
                let parent = dir
                    .rsplit_once('/')
                    .map(|(p, _)| p.to_string())
                    .unwrap_or_default();
                self.navigate_to_dir(&parent);
            }
            // 面包屑：点击压缩包名回到顶层，点击任一级目录跳转到该层。
            if crumb_label(ui, pal, &root_label, true).clicked() {
                self.navigate_to_dir("");
            }
            if !dir.is_empty() {
                let mut acc = String::new();
                for seg in dir.split('/').filter(|s| !s.is_empty()) {
                    ui.label(RichText::new("/").color(pal.text_subtle));
                    if !acc.is_empty() {
                        acc.push('/');
                    }
                    acc.push_str(seg);
                    if crumb_label(ui, pal, seg, false).clicked() {
                        self.navigate_to_dir(&acc);
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.filter_progress {
                    ui.label(
                        RichText::new(tr(lang, Msg::FilteringInProgress))
                            .small()
                            .color(pal.text_muted),
                    );
                    ui.spinner();
                }
                let selected = !self.selected_indices.is_empty();
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BtnCopy))
                        .small()
                        .enabled(selected && !self.busy),
                )
                .on_hover_text(tr(lang, Msg::CopyToClipboardTip))
                .clicked()
                {
                    self.copy_selected_to_clipboard();
                }
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BtnDeleteSelected))
                        .small()
                        .enabled(selected && !self.busy),
                )
                .on_hover_text(tr(lang, Msg::DeleteEntriesTip))
                .clicked()
                {
                    self.delete_selected_entries();
                }
            });
        });
        ui.add_space(8.0);
    }

    pub(super) fn render_empty_state(&mut self, ui: &mut Ui, pal: &theme::Palette, lang: Language) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr(lang, Msg::DropHint))
                    .size(11.5)
                    .color(pal.text_subtle),
            );
        });
        ui.add_space(4.0);
        let avail = ui.available_size();
        let inner_w = (avail.x - 52.0).max(120.0);
        let inner_h = (avail.y - 40.0).max(180.0);
        egui::Frame::NONE
            .fill(pal.surface)
            .stroke(egui::Stroke::new(1.0_f32, pal.border))
            .corner_radius(egui::CornerRadius::same(pal.radius_lg))
            .inner_margin(egui::Margin::symmetric(24, 18))
            .show(ui, |ui| {
                ui.set_min_size(egui::vec2(inner_w, inner_h));
                ui.vertical_centered(|ui| {
                    let recents = self.config.recent_archives.clone();
                    let show_recents = !recents.is_empty();
                    let rows_n = recents.len().min(6) as f32;
                    let content_h = if show_recents {
                        188.0 + rows_n * 34.0
                    } else {
                        168.0
                    };
                    let top = ((inner_h - content_h) * 0.5).max(10.0);
                    ui.add_space(top);
                    ui.label(
                        RichText::new(tr(lang, Msg::WelcomeTitle))
                            .size(22.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(tr(lang, Msg::WelcomeFormats))
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        ui.add_space(((ui.available_width() - 204.0) * 0.5).max(0.0));
                        if theme::btn(
                            ui,
                            pal,
                            theme::Btn::new(tr(lang, Msg::BtnNew))
                                .primary()
                                .min_width(96.0),
                        )
                        .clicked()
                        {
                            self.dialog = ActiveDialog::Compress;
                        }
                        if theme::btn(
                            ui,
                            pal,
                            theme::Btn::new(tr(lang, Msg::BtnOpen)).min_width(96.0),
                        )
                        .clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    tr(lang, Msg::CategoryArchivesImages),
                                    hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                                )
                                .pick_file()
                            {
                                self.open_archive(p);
                            }
                        }
                    });
                    if show_recents {
                        ui.add_space(22.0);
                        ui.label(
                            RichText::new(tr(lang, Msg::RecentOpen))
                                .size(13.0)
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.add_space(8.0);
                        let list_w = (inner_w * 0.62).clamp(420.0, 620.0);
                        ui.horizontal(|ui| {
                            ui.add_space(((ui.available_width() - list_w) * 0.5).max(0.0));
                            ui.vertical(|ui| {
                                ui.set_width(list_w);
                                for p in recents.into_iter().take(6) {
                                    let full = p.display().to_string();
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let open_resp = theme::btn(
                                            ui,
                                            pal,
                                            theme::Btn::new(full.as_str())
                                                .small()
                                                .left()
                                                .width(list_w - 42.0),
                                        )
                                        .on_hover_text(full.clone());
                                        if open_resp.clicked() {
                                            self.open_archive(p.clone());
                                        }
                                        if theme::opts_button(
                                            ui,
                                            pal,
                                            Some("×"),
                                            None,
                                            false,
                                            true,
                                            28.0,
                                            18.0,
                                            8.0,
                                        )
                                        .on_hover_text(tr(lang, Msg::RemoveRecentTip))
                                        .clicked()
                                        {
                                            self.config.recent_archives.retain(|r| r != &p);
                                            let _ = self.config.save();
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                            });
                        });
                    }
                });
            });
    }

    /// Width of the toolbar's right-side utility group (settings / queue /
    /// advanced search / encoding / risk badge), for overlap-free layout.
    pub(super) fn toolbar_right_width(&self, ui: &egui::Ui) -> f32 {
        let lang = self.config.language;
        let sp = ui.spacing().item_spacing.x;
        let active_q = self.queue_active_count();
        let badge = if active_q > 0 {
            Some(active_q.to_string())
        } else {
            None
        };
        let mut w = theme::btn_width(
            ui,
            &theme::Btn::new(tr(lang, Msg::BtnSettings)).icon(theme::Icon::Gear),
        ) + sp
            + theme::btn_width(
                ui,
                &theme::Btn::new(tr(lang, Msg::BtnQueue)).badge(badge.as_deref()),
            )
            + sp
            + theme::btn_width(ui, &theme::Btn::new(tr(lang, Msg::BtnAdvSearch)))
            + sp
            + 132.0;
        if let Some(rep) = self.visible_risk_report() {
            if !rep.flagged.is_empty() {
                w += sp + theme::risk_badge_width(ui, &rep.flagged.len().to_string());
            }
        }
        w
    }

    /// Right-aligned utility cluster, mirroring the Standard toolbar's
    /// post-spacer order: 设置 / 队列 / 高级搜索 / 编码 / 风险徽章.
    pub(super) fn render_toolbar_right(
        &mut self,
        ui: &mut egui::Ui,
        pal: &theme::Palette,
        encoding_changed: &mut Option<EncodingChoice>,
    ) {
        let lang = self.config.language;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnSettings)).icon(theme::Icon::Gear),
            )
            .clicked()
            {
                self.settings_scroll_reset = true;
                self.shell_overrides_snapshot = self.config.shell_builtin_overrides.clone();
                self.shell_new_group_for = None;
                self.dialog = ActiveDialog::Settings;
            }

            let active_q = self.queue_active_count();
            let badge = if active_q > 0 {
                Some(active_q.to_string())
            } else {
                None
            };
            if theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnQueue)).badge(badge.as_deref()),
            )
            .on_hover_text(self.queue_toolbar_label())
            .clicked()
            {
                self.queue_panel_open = !self.queue_panel_open;
            }

            if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnAdvSearch)))
                .on_hover_text(tr(lang, Msg::SearchCombinedHint))
                .clicked()
            {
                self.adv_search_open = true;
            }

            let enc_opts: Vec<(EncodingChoice, &'static str)> = EncodingChoice::all()
                .iter()
                .map(|c| (*c, c.display_name()))
                .collect();
            if let Some(new_enc) =
                theme::check_dropdown(ui, pal, "toolbar_encoding", 132.0, self.encoding, &enc_opts)
            {
                if new_enc != self.encoding {
                    *encoding_changed = Some(new_enc);
                }
            }

            if let Some(rep) = self.visible_risk_report() {
                if !rep.flagged.is_empty() {
                    let count = rep.flagged.len();
                    let danger = rep.critical_count > 0;
                    let cc = rep.critical_count;
                    let wc = rep.warning_count;
                    if theme::risk_badge(ui, pal, &count.to_string(), danger)
                        .on_hover_text(
                            tr(lang, Msg::RiskSummaryBanner)
                                .replace("{cc}", &cc.to_string())
                                .replace("{wc}", &wc.to_string()),
                        )
                        .clicked()
                    {
                        self.risk_panel_open = !self.risk_panel_open;
                    }
                }
            }
        });
    }
}
