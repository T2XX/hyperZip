use super::*;

impl HyperZipApp {
    pub(super) fn render_recovery_dialog(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut close_clicked = false;
        let modal_w = theme::modal_width(ctx, 520.0);
        theme::modal_shell(ctx, "hz_dialog_recovery", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(
                ui,
                &pal,
                tr(lang, Msg::RecoveryTitle),
                tr(lang, Msg::BtnClose),
            ) {
                close_clicked = true;
            }
            ui.add_space(8.0);

            ui.label(
                RichText::new(tr(lang, Msg::RecoveryTargetLabel))
                    .size(12.5)
                    .color(pal.text_muted),
            );
            ui.add_space(2.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter(
                                tr(lang, Msg::FilterArchives),
                                hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                            )
                            .pick_file()
                        {
                            self.rec_target = p.to_string_lossy().into_owned();
                        }
                    }
                    let input_w = ui.available_width();
                    ui.add(
                        theme::text_input(&mut self.rec_target)
                            .desired_width(input_w)
                            .hint_text(tr(lang, Msg::RecoveryHint)),
                    );
                },
            );

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (label_rect, _) =
                    ui.allocate_exact_size(egui::vec2(100.0, 24.0), egui::Sense::hover());
                ui.painter().text(
                    label_rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    tr(lang, Msg::LabelRedundancy),
                    egui::FontId::new(12.5, egui::FontFamily::Proportional),
                    pal.text_muted,
                );
                let track_w = (ui.available_width() - 8.0 - 48.0).clamp(160.0, 420.0);
                let mut redundancy = self.rec_redundancy as f32;
                theme::fluent_slider(ui, &pal, &mut redundancy, 5.0..=50.0, 1.0, track_w, "%", 0);
                self.rec_redundancy = redundancy.round().clamp(5.0, 50.0) as u8;
            });

            if !self.rec_status.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(&self.rec_status)
                        .size(12.5)
                        .color(pal.text_muted),
                );
            }

            ui.add_space(8.0);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnPar2Repair))).clicked()
                        && !self.rec_target.is_empty()
                    {
                        self.run_par2_repair(PathBuf::from(&self.rec_target));
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnPar2Verify))).clicked()
                        && !self.rec_target.is_empty()
                    {
                        self.run_par2_verify(PathBuf::from(&self.rec_target));
                    }
                    if theme::btn(
                        ui,
                        &pal,
                        theme::Btn::new(tr(lang, Msg::BtnPar2Create)).primary(),
                    )
                    .clicked()
                        && !self.rec_target.is_empty()
                    {
                        self.run_par2_create(PathBuf::from(&self.rec_target), self.rec_redundancy);
                    }
                },
            );
        });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }
}
