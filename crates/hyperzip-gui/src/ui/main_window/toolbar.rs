use super::*;

impl HyperZipApp {
    pub(super) fn render_main_toolbar(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) {
        let dark = self.is_dark();
        // ======================== TOP TOOLBAR ========================
        let toolbar_resp = egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .fill(pal.surface)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(12, 7)),
            )
            .show(ctx, |ui| {
                let (action, encoding_changed) = self.render_toolbar_actions(ui, ctx, pal, lang);
                let search = self.render_search_bar(ui, ctx, pal, lang, dark);
                self.render_content_search_hint(ctx, pal, lang, search.content_search_btn_rect);
                if let Some(new_enc) = encoding_changed {
                    self.encoding = new_enc;
                    self.config.default_encoding = self.encoding;
                    let _ = self.config.save();
                    self.redecode_current_archive();
                }
                self.render_filter_help_popup(
                    ctx,
                    ui,
                    pal,
                    lang,
                    search.bar_rect,
                    search.help_toggled,
                );
                self.render_search_options_popup(
                    ctx,
                    ui,
                    pal,
                    lang,
                    search.filter_rect,
                    search.filter_toggled,
                );
                action
            });
        // Standard `.hz-toolbar { border-bottom }`: single hairline at the
        // panel's bottom edge (below the search row).
        let tbrect = toolbar_resp.response.rect;
        ctx.layer_painter(egui::LayerId::background()).line_segment(
            [
                egui::pos2(tbrect.left(), tbrect.bottom() - 0.5),
                egui::pos2(tbrect.right(), tbrect.bottom() - 0.5),
            ],
            egui::Stroke::new(1.0_f32, pal.border),
        );

        if let Some(act) = toolbar_resp.inner {
            self.handle_adv_top_action(act);
        }
    }

    pub(super) fn render_toolbar_actions(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) -> (Option<AdvTopAction>, Option<EncodingChoice>) {
        let mut adv_rect: Option<egui::Rect> = None;
        let mut adv_toggled = false;
        let mut adv_action: Option<AdvTopAction> = None;
        let mut encoding_changed: Option<EncodingChoice> = None;
        // Row 1: brand + primary actions + right-side utilities.
        // Mirrors the Standard toolbar (flex gap + wrap): reserve the
        // utility group's width so the risk badge can never overlap the
        // left actions, and wrap it onto its own line when tight.
        let right_w = self.toolbar_right_width(ui);
        let left_w = {
            let sp = ui.spacing().item_spacing.x;
            let brand = ui
                .painter()
                .layout_no_wrap(
                    "HyperZip".to_string(),
                    egui::FontId::new(22.0, egui::FontFamily::Proportional),
                    pal.text,
                )
                .size()
                .x;
            brand
                + 8.0
                + sp * 4.0
                + theme::btn_width(ui, &theme::Btn::new(tr(lang, Msg::BtnNew)))
                + theme::btn_width(ui, &theme::Btn::new(tr(lang, Msg::BtnOpen)))
                + theme::btn_width(ui, &theme::Btn::new(tr(lang, Msg::BtnExtract)))
                + theme::btn_width(ui, &theme::Btn::new(tr(lang, Msg::BtnAdvanced)))
        };
        let right_inline = ui.available_width() >= left_w + 8.0 + right_w;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                RichText::new("HyperZip")
                    .size(22.0)
                    .strong()
                    .color(pal.text),
            );
            ui.add_space(8.0);

            if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnNew)).primary()).clicked() {
                self.dialog = ActiveDialog::Compress;
            }
            if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnOpen))).clicked() {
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
            let has_archive = self.current_path.is_some();
            let smart_extract = self.config.smart_extract_enabled;
            let extract_resp = theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnExtract)).enabled(has_archive && !self.busy),
            )
            .on_hover_text(if smart_extract {
                tr(lang, Msg::BtnExtractHoverSmart)
            } else {
                tr(lang, Msg::BtnExtractHover)
            });
            if extract_resp.clicked() {
                self.extract_interactive(smart_extract);
            }

            let adv_resp = theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnAdvanced)).active(self.menu_advanced_open),
            );
            if adv_resp.clicked() {
                self.menu_advanced_open = !self.menu_advanced_open;
                adv_toggled = true;
            }
            adv_rect = Some(adv_resp.rect);

            if right_inline {
                self.render_toolbar_right(ui, pal, &mut encoding_changed);
            }
        });
        if !right_inline {
            // Standard flex-wrap: the utility group drops onto its own
            // toolbar line, packed to the left. Allocate a bounded
            // strip (32px, .hz-btn min-height) so the group is centered
            // within one toolbar row — a bare with_layout(right_to_left)
            // here would span the whole remaining panel height and the
            // row would float mid-window at very small sizes.
            ui.add_space(4.0);
            let right_w = self.toolbar_right_width(ui);
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    self.render_toolbar_right(ui, pal, &mut encoding_changed);
                },
            );
        }

        // Advanced overflow menu popup
        if self.menu_advanced_open {
            if let Some(rect) = adv_rect {
                let ctx_clone = ctx.clone();
                let area_resp = egui::Area::new(ui.make_persistent_id("adv_top_menu"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(rect.left_bottom() + egui::vec2(0.0, 4.0))
                    .show(&ctx_clone, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        theme::menu_frame(pal).show(ui, |ui| {
                            ui.set_min_width(224.0);
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuDiffPatch)).clicked() {
                                adv_action = Some(AdvTopAction::Diff);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuAddFiles)).clicked() {
                                adv_action = Some(AdvTopAction::AddFiles);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuAddFolder)).clicked() {
                                adv_action = Some(AdvTopAction::AddFolder);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuHashManifest)).clicked()
                            {
                                adv_action = Some(AdvTopAction::Hash);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuEnqueueExtract))
                                .clicked()
                            {
                                adv_action = Some(AdvTopAction::ExtractQueue);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuRepack)).clicked() {
                                adv_action = Some(AdvTopAction::Repack);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuBatchConvert)).clicked()
                            {
                                adv_action = Some(AdvTopAction::BatchConvert);
                            }
                            if theme::menu_item(ui, pal, tr(lang, Msg::MenuPar2Recovery)).clicked()
                            {
                                adv_action = Some(AdvTopAction::Recovery);
                            }
                        });
                    });
                let clicked_outside = !adv_toggled
                    && adv_action.is_none()
                    && ctx.input(|i| i.pointer.any_click())
                    && ctx
                        .input(|i| i.pointer.latest_pos())
                        .map(|pos| !area_resp.response.rect.contains(pos) && !rect.contains(pos))
                        .unwrap_or(false);
                let escaped = !adv_toggled && ctx.input(|i| i.key_pressed(Key::Escape));
                if adv_action.is_some() || clicked_outside || escaped {
                    self.menu_advanced_open = false;
                }
            }
        }
        (adv_action, encoding_changed)
    }
}
