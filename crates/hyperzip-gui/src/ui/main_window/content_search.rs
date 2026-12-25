use super::*;

impl HyperZipApp {
    pub(super) fn render_content_search_panel(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) {
        // ======================== FULL-TEXT SEARCH RESULTS PANEL ========================
        if self.content_search_active
            || (!self.content_search_hits.is_empty() && self.content_search_done)
        {
            egui::TopBottomPanel::bottom("content_search_panel")
                .frame(
                    egui::Frame::side_top_panel(&ctx.style())
                        .fill(pal.surface)
                        .stroke(egui::Stroke::new(1.0_f32, pal.border))
                        .inner_margin(egui::Margin::symmetric(16, 8)),
                )
                .resizable(true)
                .default_height(220.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(lang, Msg::ContentSearchTitle))
                                .strong()
                                .color(pal.text),
                        );
                        if !self.content_query.is_empty() {
                            ui.label(
                                RichText::new(
                                    tr(lang, Msg::ContentSearchKeyword)
                                        .replace("{query}", &self.content_query),
                                )
                                .color(pal.text_muted),
                            );
                        }
                        ui.label(
                            RichText::new(
                                tr(lang, Msg::ContentSearchHitCount)
                                    .replace("{n}", &self.content_search_hits.len().to_string()),
                            )
                            .color(pal.text_muted),
                        );
                        if self.content_search_active {
                            ui.spinner();
                            ui.label(
                                RichText::new(tr(lang, Msg::ContentSearchScanning))
                                    .color(pal.text_muted),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnCloseSmall)))
                                .clicked()
                            {
                                self.content_search_active = false;
                                self.content_search_hits.clear();
                                self.content_search_done = false;
                            }
                        });
                    });
                    let (line, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 1.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(line, 0.0, pal.border);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let mut preview_idx: Option<usize> = None;
                        for hit in &self.content_search_hits {
                            ui.horizontal(|ui| {
                                if theme::btn(
                                    ui,
                                    pal,
                                    theme::Btn::new(tr(lang, Msg::BtnPreviewSmall)),
                                )
                                .on_hover_text(tr(lang, Msg::PreviewOpenTip))
                                .clicked()
                                {
                                    preview_idx = Some(hit.entry_index);
                                }
                                ui.label(RichText::new(&hit.path).strong().color(pal.text));
                                ui.label(
                                    RichText::new(format!(":{}", hit.line))
                                        .monospace()
                                        .small()
                                        .color(pal.text_muted),
                                );
                                ui.label(
                                    RichText::new(&hit.snippet).small().color(pal.text_subtle),
                                );
                            });
                        }
                        if let Some(idx) = preview_idx {
                            self.preview_entry(ctx, idx);
                            self.selected_indices.clear();
                            self.selected_indices.insert(idx);
                            self.last_selected_row = Some(idx);
                        }
                    });
                });
        }
    }
}
