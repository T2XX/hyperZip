use super::*;

impl HyperZipApp {
    pub(super) fn render_risk_panel(&mut self, ctx: &Context, pal: &theme::Palette) {
        let Some(rep) = self.visible_risk_report() else {
            return;
        };
        if rep.flagged.is_empty() {
            return;
        }
        // Phase 3.3: capture flagged paths before borrow ends.
        let flagged_paths: Vec<String> = rep.flagged.iter().map(|r| r.path.clone()).collect();
        egui::SidePanel::right("risk_panel")
            .frame(
                egui::Frame::NONE
                    .fill(pal.overlay)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border_strong))
                    .corner_radius(egui::CornerRadius::same(pal.radius_lg))
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .resizable(true)
            .default_width(320.0)
            .show(ctx, |ui| {
                let lang = self.config.language;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(
                            tr(lang, Msg::RiskTitle).replace("{n}", &rep.flagged.len().to_string()),
                        )
                        .strong()
                        .size(15.0)
                        .color(pal.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                        .clicked()
                        {
                            self.risk_panel_open = false;
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        pal.danger,
                        tr(lang, Msg::RiskCritical).replace("{n}", &rep.critical_count.to_string()),
                    );
                    ui.colored_label(
                        pal.warn,
                        tr(lang, Msg::RiskWarning).replace("{n}", &rep.warning_count.to_string()),
                    );
                });
                theme::settings_divider(ui, pal);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for item in &rep.flagged {
                        let color = if item.level == hyperzip_core::RiskLevel::Critical {
                            pal.danger
                        } else {
                            pal.warn
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(
                                color,
                                if item.level == hyperzip_core::RiskLevel::Critical {
                                    tr(lang, Msg::RiskCritical).replace("{n}", "")
                                } else {
                                    tr(lang, Msg::RiskWarning).replace("{n}", "")
                                },
                            );
                            ui.label(
                                RichText::new(&item.path)
                                    .monospace()
                                    .size(11.5)
                                    .color(pal.text),
                            );
                        });
                        ui.label(
                            RichText::new(item.summary(lang))
                                .small()
                                .color(pal.text_muted),
                        );
                        theme::settings_divider(ui, pal);
                    }
                });

                // Phase 3.3: bottom fixed action row.
                ui.add_space(8.0);
                theme::settings_divider(ui, pal);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    // Primary: extract whitelist (entries NOT flagged).
                    if theme::btn(
                        ui,
                        pal,
                        theme::Btn::new(tr(self.config.language, Msg::BtnExtractWhitelist))
                            .primary(),
                    )
                    .clicked()
                    {
                        if let Some(dest) = rfd::FileDialog::new().pick_folder() {
                            if let Some(arc) = self.current_path.clone() {
                                let smart = self.config.smart_extract_enabled;
                                // Filter entries: keep only those not flagged.
                                let allowed: Vec<String> = self
                                    .entries
                                    .iter()
                                    .filter(|e| !flagged_paths.contains(&e.path))
                                    .map(|e| e.path.clone())
                                    .collect();
                                self.run_extract_for(arc, dest, smart, allowed);
                            }
                        }
                    }
                    // Secondary: extract everything (requires explicit confirmation).
                    if theme::btn(
                        ui,
                        pal,
                        theme::Btn::new(tr(self.config.language, Msg::BtnExtractAll)),
                    )
                    .clicked()
                    {
                        let lang = self.config.language;
                        self.confirm_modal = Some(ConfirmState {
                            title: tr(lang, Msg::RiskExtractAllConfirmTitle).to_string(),
                            message: tr(lang, Msg::RiskExtractAllConfirmBody)
                                .replace("{count}", &rep.flagged.len().to_string()),
                            action: ConfirmAction::ExtractAllAnyway,
                        });
                    }
                });
            });
    }

    pub(super) fn render_repack_modal(&mut self, ctx: &Context, pal: &theme::Palette) {
        if !self.repack_modal_open {
            return;
        }
        let mut start = false;
        let mut cancel = false;
        let Some(arc) = self.current_path.clone() else {
            self.repack_modal_open = false;
            return;
        };
        let modal_w = theme::modal_width(ctx, 480.0);
        let mut dict_f = self.repack_dict_mb as f32;
        theme::modal_shell(ctx, "hz_dialog_repack", pal, modal_w, |ui| {
            let lang = self.config.language;
            if theme::modal_header(ui, pal, tr(lang, Msg::RepackTitle), tr(lang, Msg::BtnClose)) {
                cancel = true;
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(arc.display().to_string())
                    .monospace()
                    .size(11.5)
                    .color(pal.text_muted),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(lang, Msg::RepackTargetFormat))
                    .size(12.5)
                    .color(pal.text_muted),
            );
            ui.horizontal(|ui| {
                if theme::pill(
                    ui,
                    pal,
                    tr(lang, Msg::RepackFormat7z),
                    self.repack_format_7z,
                )
                .clicked()
                {
                    self.repack_format_7z = true;
                }
                if theme::pill(
                    ui,
                    pal,
                    tr(lang, Msg::RepackFormatZip),
                    !self.repack_format_7z,
                )
                .clicked()
                {
                    self.repack_format_7z = false;
                }
            });
            ui.add_space(10.0);
            // dict-size slider (1..=128 MB, default 32)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelDictSize))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                theme::fluent_slider(
                    ui,
                    pal,
                    &mut dict_f,
                    1.0..=128.0,
                    1.0,
                    ui.available_width().max(160.0),
                    "",
                    0,
                );
                ui.label(
                    RichText::new(format!("{} MB", dict_f.round() as u32))
                        .size(12.0)
                        .color(pal.text),
                );
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr(lang, Msg::RepackDesc))
                    .small()
                    .color(pal.text_subtle),
            );
            ui.add_space(10.0);
            theme::settings_divider(ui, pal);
            ui.add_space(6.0);
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BtnRepackStart)).primary(),
                )
                .clicked()
                {
                    start = true;
                }
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                    cancel = true;
                }
            });
        });
        if start {
            let fmt = if self.repack_format_7z {
                hyperzip_core::ArchiveFormat::SevenZ
            } else {
                hyperzip_core::ArchiveFormat::Zip
            };
            self.repack_dict_mb = dict_f.round().clamp(1.0, 128.0) as u32;
            self.repack_modal_open = false;
            self.run_repack_to(fmt, Vec::new());
        } else if cancel {
            self.repack_modal_open = false;
        }
    }

    pub(super) fn render_health_strip(&mut self, ui: &mut Ui) {
        let report = self.health_report.clone();
        let scanning = self.health_scanning;
        let error = self.health_error.clone();
        let busy = self.busy || scanning;
        let archive_path = self.current_path.clone();
        let has_recovery = report
            .as_ref()
            .map(|r| r.has_recovery_record)
            .unwrap_or(false);
        let bad_count = report
            .as_ref()
            .map(|r| r.corrupted_entries.len())
            .unwrap_or(0);
        let has_skipped = report.as_ref().is_some_and(|r| r.skipped_entries > 0);
        let stopped = self.health_stopped;
        let progress = self.health_progress;
        let open_hash = std::cell::Cell::new(false);
        let lang = self.config.language;

        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut action: Option<&'static str> = None;
        let auto_check = std::cell::Cell::new(self.config.auto_health_check);

        theme::settings_card(ui, &pal, |ui| {
            // Compact rows: egui reserves `interact_size.y` (32px here) as the
            // minimum height of every `ui.horizontal` row, which made the strip
            // feel double-spaced. Cap it locally so rows hug their content.
            ui.spacing_mut().interact_size.y = 16.0;
            let (pct, status, status_color) = if scanning && report.is_none() {
                // Live progress: share of scheduled entries verified so far.
                let status = if let Some((done, total)) = progress {
                    format!("{} {done}/{total}", tr(lang, Msg::HealthScanning))
                } else {
                    tr(lang, Msg::HealthScanning).to_string()
                };
                let pct = if let Some((done, total)) = progress {
                    (done * 100)
                        .checked_div(total)
                        .map(|v| format!("{}%", v.min(100)))
                        .unwrap_or_else(|| "…".to_string())
                } else {
                    "…".to_string()
                };
                (pct, status, pal.text_muted)
            } else if let Some(err) = &error {
                (
                    "!".to_string(),
                    tr(lang, Msg::HealthError).replace("{err}", err),
                    pal.danger,
                )
            } else if stopped && report.is_none() {
                (
                    "—".to_string(),
                    tr(lang, Msg::HealthStopped).to_string(),
                    pal.text_muted,
                )
            } else if let Some(rep) = &report {
                let color = if bad_count == 0 {
                    pal.ok
                } else if rep.corrupted_ratio >= 0.5 {
                    pal.danger
                } else {
                    pal.warn
                };
                let status = if bad_count > 0 {
                    tr(lang, Msg::HealthBadDetected).replace("{bad_count}", &bad_count.to_string())
                } else if rep.checked_entries == 0 && rep.skipped_entries > 0 {
                    // Every entry was skipped by the size cap — nothing verified.
                    tr(lang, Msg::HealthLargeSkipped)
                        .replace("{n}", &rep.skipped_entries.to_string())
                } else if rep.skipped_entries > 0 {
                    format!(
                        "{} · {}",
                        tr(lang, Msg::HealthAllPassed),
                        tr(lang, Msg::HealthLargeSkipped)
                            .replace("{n}", &rep.skipped_entries.to_string())
                    )
                } else {
                    tr(lang, Msg::HealthAllPassed).to_string()
                };
                (rep.health_percent_text.clone(), status, color)
            } else {
                (
                    "—".to_string(),
                    tr(lang, Msg::HealthNotChecked).to_string(),
                    pal.text_muted,
                )
            };

            let draw_score = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().interact_size.y = 16.0;
                        ui.spacing_mut().icon_width = 14.0;
                        ui.label(
                            RichText::new(tr(lang, Msg::HealthTitle))
                                .size(11.5)
                                .color(pal.text_muted),
                        );
                        let mut auto_val = auto_check.get();
                        ui.checkbox(
                            &mut auto_val,
                            RichText::new(tr(lang, Msg::HealthAutoCheck))
                                .size(11.0)
                                .color(pal.text_muted),
                        )
                        .on_hover_text(tr(lang, Msg::HealthAutoCheckTip));
                        auto_check.set(auto_val);
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&pct).size(24.0).strong().color(status_color));
                        if scanning {
                            ui.spinner();
                        }
                    });
                    let status_resp =
                        ui.label(RichText::new(&status).size(11.5).color(status_color));
                    if has_skipped {
                        status_resp.on_hover_text(tr(lang, Msg::HealthAutoCheckLargeTip));
                    }
                });
            };

            // Standard `.hz-health-actions`: a compact 2-column grid of
            // equal-width buttons (8px gaps), order 停止校验 / 重新校验 /
            // [抢救修复] / 生成 PAR2 / 校验 PAR2 / 用 PAR2 修复. Rows use
            // fixed-height children so the grid never stretches across the
            // card height.
            let act_items: Vec<(&'static str, &'static str, bool)> = {
                let mut v: Vec<(&'static str, &'static str, bool)> = Vec::new();
                if scanning {
                    v.push((tr(lang, Msg::BtnStopScan), "stop_scan", true));
                }
                v.push((tr(lang, Msg::BtnRecheck), "scan", !busy));
                // The fast auto-scan skipped large entries — offer to finish them.
                if has_skipped && !scanning {
                    v.push((tr(lang, Msg::BtnVerifyLarge), "scan_full", !busy));
                }
                if bad_count > 0 {
                    v.push((tr(lang, Msg::BtnSalvage), "salvage", !busy));
                }
                v.push((tr(lang, Msg::BtnGeneratePar2), "par2_open_recovery", !busy));
                v.push((
                    tr(lang, Msg::BtnVerifyPar2),
                    "par2_verify",
                    !busy && has_recovery,
                ));
                v.push((
                    tr(lang, Msg::BtnRepairWithPar2),
                    "par2_repair",
                    !busy && has_recovery,
                ));
                // Simple on-demand digest dialog (whole-archive fingerprint).
                v.push((tr(lang, Msg::BtnQuickHash), "quick_hash", !busy));
                v
            };
            let act_col_w = act_items
                .iter()
                .map(|(l, _, _)| theme::btn_width(ui, &theme::Btn::new(l).small()))
                .fold(0.0_f32, f32::max);
            let act_row_w = act_col_w * 2.0 + 8.0;
            let act_rows = act_items.len().div_ceil(2);
            let act_block_h = (act_rows * 26 + act_rows.saturating_sub(1) * 4).max(48) as f32;
            let draw_actions = |ui: &mut Ui, action: &mut Option<&'static str>| {
                for row in act_items.chunks(2) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (label, act, enabled) in row {
                            let resp = theme::btn(
                                ui,
                                &pal,
                                theme::Btn::new(label)
                                    .small()
                                    .width(act_col_w)
                                    .enabled(*enabled),
                            );
                            let resp = match *act {
                                "par2_open_recovery" => {
                                    resp.on_hover_text(tr(lang, Msg::BtnGeneratePar2Tip))
                                }
                                "salvage" => resp.on_hover_text(tr(lang, Msg::BtnSalvageTip)),
                                _ => resp,
                            };
                            if resp.clicked() {
                                *action = Some(act);
                            }
                        }
                    });
                }
            };

            let draw_meta = |ui: &mut Ui| {
                let checked = report
                    .as_ref()
                    .map(|r| r.checked_entries.to_string())
                    .unwrap_or_else(|| "—".to_string());
                let (recovery_text, recovery_color) = if report.is_none() {
                    ("—".to_string(), pal.text_subtle)
                } else if has_recovery {
                    (tr(lang, Msg::Par2Generated).to_string(), pal.ok)
                } else {
                    (tr(lang, Msg::Par2NotGenerated).to_string(), pal.text_subtle)
                };

                let kv_row = |ui: &mut Ui,
                              key: &str,
                              value: &str,
                              color: egui::Color32,
                              mono: bool,
                              copy: Option<&str>| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(key).size(11.5).color(pal.text_muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut text = RichText::new(value).size(11.5).color(color);
                            if mono {
                                text = text.monospace();
                            }
                            let label = egui::Label::new(text).truncate();
                            let label = if copy.is_some() {
                                label.sense(egui::Sense::click())
                            } else {
                                label
                            };
                            let resp = ui.add(label);
                            if let Some(full) = copy {
                                if resp.clicked() {
                                    ui.ctx().copy_text(full.to_string());
                                }
                                resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(tr(lang, Msg::ClickCopyBlake3));
                            }
                        });
                    });
                };

                kv_row(
                    ui,
                    tr(lang, Msg::HealthCheckedEntries),
                    &checked,
                    pal.text,
                    false,
                    None,
                );
                // The scan verifies per-entry CRC only; the archive-level digest
                // is computed on demand through the hash dialog.
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr(lang, Msg::HealthBlake3))
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let resp = ui.add(
                            egui::Label::new(RichText::new("—").size(11.5).color(pal.text_subtle))
                                .sense(egui::Sense::click()),
                        );
                        if resp.clicked() {
                            open_hash.set(true);
                        }
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tr(lang, Msg::HealthBlake3Hint));
                    });
                });
                kv_row(
                    ui,
                    tr(lang, Msg::HealthRecoveryRecord),
                    &recovery_text,
                    recovery_color,
                    false,
                    None,
                );
            };

            // Standard-style three-segment row: score | key-value column |
            // 2x2 button grid, all on one vertically-centered line. Falls
            // back to a stacked layout when the window is too narrow.
            let wide = ui.available_width() >= 620.0;
            if wide {
                // Standard `.hz-health` flex row: score tile (min-width 140px)
                // | 24px column gap | border-left + 20px padding-left | meta
                // tile that grows to fill the leftover space (flex: 1 1 280px,
                // so the full BLAKE3 stays visible at normal widths and the
                // values sit flush against the actions grid — no dead band)
                // | 24px column gap | fixed actions grid at the right edge.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(140.0, 48.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| draw_score(ui),
                    );
                    ui.add_space(24.0);
                    let (vline, _) =
                        ui.allocate_exact_size(egui::vec2(1.0, 40.0), egui::Sense::hover());
                    ui.painter().rect_filled(vline, 0.0, pal.border);
                    ui.add_space(20.0);
                    let meta_w = (ui.available_width() - act_row_w - 24.0).max(220.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(meta_w, 48.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            draw_meta(ui);
                        },
                    );
                    ui.add_space(24.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(act_row_w, act_block_h),
                        egui::Layout::top_down_justified(egui::Align::LEFT),
                        |ui| {
                            draw_actions(ui, &mut action);
                        },
                    );
                });
            } else {
                // Narrow: score + buttons on the first row, key-value column
                // full-width below.
                ui.horizontal(|ui| {
                    draw_score(ui);
                    ui.add_space(10.0);
                    let (vline, _) =
                        ui.allocate_exact_size(egui::vec2(1.0, 40.0), egui::Sense::hover());
                    ui.painter().rect_filled(vline, 0.0, pal.border);
                    ui.add_space(10.0);
                    let slack = (ui.available_width() - act_row_w).max(0.0);
                    ui.add_space(slack);
                    ui.allocate_ui_with_layout(
                        egui::vec2(act_row_w, act_block_h),
                        egui::Layout::top_down_justified(egui::Align::LEFT),
                        |ui| {
                            draw_actions(ui, &mut action);
                        },
                    );
                });
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                draw_meta(ui);
            }

            if let Some(rep) = &report {
                if !rep.corrupted_entries.is_empty() {
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(
                        tr(lang, Msg::HealthBadList)
                            .replace("{n}", &rep.corrupted_entries.len().to_string()),
                    )
                    .default_open(false)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(140.0)
                            .show(ui, |ui| {
                                for e in &rep.corrupted_entries {
                                    let label = if e.path.is_empty() {
                                        format!("[{}] {}", e.kind, e.detail)
                                    } else {
                                        format!("{}  [{}]  {}", e.path, e.kind, e.detail)
                                    };
                                    ui.label(RichText::new(label).size(11.5).color(pal.text_muted));
                                }
                            });
                    });
                }
            }
        });

        if auto_check.get() != self.config.auto_health_check {
            self.config.auto_health_check = auto_check.get();
            let _ = self.config.save();
        }

        // Clicking the BLAKE3 row opens the simple digest dialog.
        if open_hash.get() {
            self.qh_running = false;
            self.qh_result = None;
            self.qh_error = None;
            self.dialog = ActiveDialog::QuickHash;
        }

        match action {
            // 重新校验 = the same fast pass as the automatic check: small
            // entries only (large ones are left to 补充校验大文件).
            Some("scan") => self.start_health_scan(),
            Some("scan_full") => self.start_health_scan_full(),
            Some("stop_scan") => self.stop_health_scan(),
            Some("quick_hash") => {
                self.qh_running = false;
                self.qh_result = None;
                self.qh_error = None;
                self.dialog = ActiveDialog::QuickHash;
            }
            Some("par2_open_recovery") => {
                // Phase 3.6: open the Recovery dialog so the user can pick redundancy.
                if let Some(p) = archive_path {
                    self.rec_target = p.to_string_lossy().into_owned();
                }
                self.dialog = ActiveDialog::Recovery;
            }
            Some("par2_create") => {
                if let Some(p) = archive_path {
                    self.run_par2_create(p, 10);
                }
            }
            Some("par2_verify") => {
                if let Some(p) = archive_path {
                    self.run_par2_verify(p);
                }
            }
            Some("par2_repair") => {
                if let Some(p) = archive_path {
                    self.run_par2_repair(p);
                }
            }
            Some("salvage") => {
                if let Some(p) = archive_path {
                    if let Some(out) = rfd::FileDialog::new().pick_folder() {
                        self.run_salvage_repair(p, out);
                    }
                }
            }
            _ => {}
        }
    }
}
