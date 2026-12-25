use super::*;

impl HyperZipApp {
    pub(super) fn render_settings_security(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        pal: &theme::Palette,
    ) {
        theme::settings_section_header(ui, pal, tr(lang, Msg::LabelSecurityShield));
        theme::settings_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelZipBombRatio))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                let mut ratio = self.config.security.max_compression_ratio as f32;
                if theme::fluent_slider(ui, pal, &mut ratio, 20.0..=500.0, 10.0, 200.0, "x", 0)
                    .changed()
                {
                    self.config.security.max_compression_ratio = ratio as f64;
                    let _ = self.config.save();
                }
            });
            ui.add_space(4.0);
            // Phase 3.4: missing threshold fields
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelMinFileSize))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                let mut min_mb =
                    (self.config.security.ratio_check_min_bytes / (1024 * 1024)) as f32;
                if theme::fluent_slider(ui, pal, &mut min_mb, 1.0..=256.0, 1.0, 200.0, " MiB", 0)
                    .changed()
                {
                    self.config.security.ratio_check_min_bytes =
                        (min_mb.round() as u64) * 1024 * 1024;
                    let _ = self.config.save();
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelMaxTotalExtract))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                let mut total_gib =
                    (self.config.security.max_total_extracted_bytes / (1024 * 1024 * 1024)) as f32;
                if theme::fluent_slider(ui, pal, &mut total_gib, 1.0..=500.0, 1.0, 200.0, " GiB", 0)
                    .changed()
                {
                    self.config.security.max_total_extracted_bytes =
                        (total_gib.round() as u64) * 1024 * 1024 * 1024;
                    let _ = self.config.save();
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelMaxSingleFile))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                let mut file_gib =
                    (self.config.security.max_single_file_bytes / (1024 * 1024 * 1024)) as f32;
                if theme::fluent_slider(ui, pal, &mut file_gib, 1.0..=200.0, 1.0, 200.0, " GiB", 0)
                    .changed()
                {
                    self.config.security.max_single_file_bytes =
                        (file_gib.round() as u64) * 1024 * 1024 * 1024;
                    let _ = self.config.save();
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelMaxEntries))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                let mut entries_k = (self.config.security.max_entry_count as f32) / 1000.0;
                if theme::fluent_slider(
                    ui,
                    pal,
                    &mut entries_k,
                    10.0..=10000.0,
                    10.0,
                    200.0,
                    "k",
                    0,
                )
                .changed()
                {
                    self.config.security.max_entry_count = (entries_k.round() as usize) * 1000;
                    let _ = self.config.save();
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::LabelMaxNesting))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                let mut depth = self.config.security.max_nesting_depth as f32;
                if theme::fluent_slider(
                    ui,
                    pal,
                    &mut depth,
                    8.0..=256.0,
                    1.0,
                    200.0,
                    tr(lang, Msg::NestingSuffix),
                    0,
                )
                .changed()
                {
                    self.config.security.max_nesting_depth = depth.round() as usize;
                    let _ = self.config.save();
                }
            });
            ui.add_space(4.0);
            ui.checkbox(
                &mut self.config.security.block_symlink_escape,
                tr(lang, Msg::CheckboxBlockSymlink),
            );
            ui.checkbox(
                &mut self.config.security.block_ntfs_ads,
                tr(lang, Msg::CheckboxBlockAds),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr(lang, Msg::LabelInboundShield))
                    .strong()
                    .size(13.0)
                    .color(pal.text),
            );
            ui.add_space(2.0);
            ui.checkbox(
                &mut self.config.security.propagate_motw,
                tr(lang, Msg::CheckboxPropagateMotw),
            );
            ui.checkbox(
                &mut self.config.security.warn_dangerous_extensions,
                tr(lang, Msg::CheckboxDangerousExt),
            );
            ui.checkbox(
                &mut self.config.security.only_show_critical_risks,
                tr(lang, Msg::CheckboxOnlyCritical),
            );
            ui.checkbox(
                &mut self.config.security.block_rtlo_names,
                tr(lang, Msg::CheckboxBlockRtlo),
            );
            ui.checkbox(
                &mut self.config.security.amsi_scan_enabled,
                tr(lang, Msg::CheckboxAmsiScan),
            );
            let mut defender_scan = self.config.security.defender_scan_before_extract
                && !self.config.security.skip_defender_protection;
            if ui
                .checkbox(&mut defender_scan, tr(lang, Msg::CheckboxDefenderScan))
                .changed()
            {
                self.config.security.defender_scan_before_extract = defender_scan;
                self.config.security.skip_defender_protection = false;
            }
            ui.add_space(6.0);
            let mut require_hello = self.config.require_windows_hello_for_vault;
            if ui
                .checkbox(&mut require_hello, tr(lang, Msg::CheckboxVaultHello))
                .changed()
            {
                let _ = self.apply_require_windows_hello(require_hello);
            }
            if !self.vault_hello_status.is_empty() {
                ui.colored_label(pal.danger, &self.vault_hello_status);
            }
            // Phase 3.4: 恢复默认安全策略 button
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BtnResetSecurityPolicy)),
                )
                .on_hover_text(tr(lang, Msg::SecurityResetTip))
                .clicked()
                {
                    self.config.security = hyperzip_core::security::SecurityPolicy::default();
                    let _ = self.config.save();
                }
            });
        });
    }
}
