use super::*;

pub(super) struct SearchBarState {
    pub(super) bar_rect: Option<egui::Rect>,
    pub(super) filter_rect: Option<egui::Rect>,
    pub(super) content_search_btn_rect: Option<egui::Rect>,
    pub(super) help_toggled: bool,
    pub(super) filter_toggled: bool,
}

impl HyperZipApp {
    pub(super) fn render_search_bar(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
        dark: bool,
    ) -> SearchBarState {
        let mut filter_rect: Option<egui::Rect> = None;
        let mut filter_toggled = false;
        let mut content_search_btn_rect: Option<egui::Rect> = None;
        let mut bar_rect: Option<egui::Rect> = None;
        let mut help_toggled = false;
        let mut search_focused = false;
        ui.add_space(6.0);

        // Row 2: Standard-style single full-width search bar
        ui.horizontal(|ui| {
            let full_w = ui.available_width();
            let (bg, border, accent) =
                theme::search_bar_colors(&self.config, dark, self.translucent_active);
            let hint_active = self
                .content_search_hint_at
                .map(|t| t.elapsed().as_millis() < 2500)
                .unwrap_or(false);
            let frame_stroke = if hint_active { pal.warn } else { border };
            let search_frame = egui::Frame::NONE
                .fill(bg)
                .stroke(egui::Stroke::new(
                    if hint_active { 1.5_f32 } else { 1.0_f32 },
                    frame_stroke,
                ))
                .corner_radius(egui::CornerRadius::same(pal.radius))
                .inner_margin(egui::Margin::symmetric(10, 1));
            let bar_resp = search_frame.show(ui, |ui| {
                ui.set_min_width((full_w - 20.0).max(200.0));
                ui.horizontal(|ui| {
                    ui.set_min_height(30.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    theme::icon_label(ui, theme::Icon::Search, pal.text_muted, 14.0);
                    let hint = if self.use_regex {
                        tr(lang, Msg::RegexInputHint)
                    } else {
                        tr(lang, Msg::SearchPlaceholder)
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let scope_resp = theme::opts_button(
                            ui,
                            pal,
                            Some(self.search_scope.label(lang)),
                            Some(theme::Icon::ScopeArchive),
                            self.show_search_opts,
                            true,
                            26.0,
                            12.0,
                            8.0,
                        )
                        .on_hover_text(tr(lang, Msg::SearchScopeFilterTip));
                        if scope_resp.clicked() {
                            self.show_search_opts = !self.show_search_opts;
                            filter_toggled = true;
                        }
                        filter_rect = Some(scope_resp.rect);

                        let can_search = self.current_path.is_some() && !self.entries.is_empty();
                        let cs_resp = theme::opts_button(
                            ui,
                            pal,
                            Some(tr(lang, Msg::BtnContentSearch)),
                            Some(theme::Icon::Search),
                            self.content_search_active,
                            can_search && !self.content_search_active,
                            26.0,
                            12.0,
                            8.0,
                        )
                        .on_hover_text(tr(lang, Msg::ContentSearchDesc));
                        if cs_resp.clicked() {
                            let q = if self.search_query.contains(|c: char| !c.is_whitespace()) {
                                self.search_query.clone()
                            } else {
                                String::new()
                            };
                            if q.is_empty() {
                                self.search_focus_requested = true;
                                self.content_search_hint_at = Some(Instant::now());
                                self.status_is_error = false;
                                ctx.request_repaint();
                            } else {
                                self.content_query = q;
                                self.run_content_search(self.content_query.clone());
                            }
                        }
                        content_search_btn_rect = Some(cs_resp.rect);

                        if self.content_search_active {
                            if theme::opts_button(
                                ui,
                                pal,
                                Some(tr(lang, Msg::BtnStop)),
                                None,
                                false,
                                true,
                                26.0,
                                12.0,
                                8.0,
                            )
                            .clicked()
                            {
                                self.cancel_content_search();
                            }
                            ui.label(
                                RichText::new(
                                    tr(lang, Msg::ScanProgress)
                                        .replace("{done}", &self.content_search_scanned.to_string())
                                        .replace("{total}", &self.content_search_total.to_string()),
                                )
                                .small()
                                .color(pal.text_muted),
                            );
                        }

                        if self.filter_progress {
                            ui.spinner();
                        }

                        let help = theme::opts_button(
                            ui,
                            pal,
                            Some("?"),
                            None,
                            self.show_filter_help,
                            true,
                            22.0,
                            13.0,
                            5.0,
                        )
                        .on_hover_text(tr(lang, Msg::FilterSyntaxTip));
                        if help.clicked() {
                            self.show_filter_help = !self.show_filter_help;
                            help_toggled = true;
                        }

                        if !self.search_query.is_empty()
                            && theme::opts_button(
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
                            .on_hover_text(tr(lang, Msg::BtnClearSmall))
                            .clicked()
                        {
                            self.search_query.clear();
                            self.content_search_hint_at = None;
                            self.rebuild_filter_and_sort();
                            self.search_focus_requested = true;
                        }

                        let input_w = ui.available_width().max(120.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.search_query)
                                .id(egui::Id::new("hz_search_text_input"))
                                .frame(false)
                                .desired_width(input_w)
                                .horizontal_align(egui::Align::LEFT)
                                .vertical_align(egui::Align::Center)
                                .hint_text(hint),
                        );
                        if resp.changed() {
                            self.content_search_hint_at = None;
                            self.schedule_filter_debounce();
                        }
                        if self.search_focus_requested {
                            resp.request_focus();
                            self.search_focus_requested = false;
                        }
                        if resp.has_focus() {
                            search_focused = true;
                        }
                    });
                });
            });
            bar_rect = Some(bar_resp.response.rect);
            if search_focused {
                ui.painter().rect_stroke(
                    bar_resp.response.rect,
                    egui::CornerRadius::same(pal.radius),
                    egui::Stroke::new(1.0_f32, accent),
                    egui::StrokeKind::Inside,
                );
            }
        });
        SearchBarState {
            bar_rect,
            filter_rect,
            content_search_btn_rect,
            help_toggled,
            filter_toggled,
        }
    }
}
