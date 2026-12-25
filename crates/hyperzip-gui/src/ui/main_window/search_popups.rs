use super::*;

impl HyperZipApp {
    pub(super) fn render_content_search_hint(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
        content_search_btn_rect: Option<egui::Rect>,
    ) {
        // Contextual hint anchored under the content-search button.
        if let Some(at) = self.content_search_hint_at {
            if at.elapsed().as_millis() < 2500 {
                if let Some(rect) = content_search_btn_rect {
                    let ctx_clone = ctx.clone();
                    let screen = ctx.screen_rect();
                    let x = (rect.center().x - 100.0)
                        .clamp(screen.left() + 8.0, (screen.right() - 208.0).max(8.0));
                    let y = rect.bottom() + 6.0;
                    egui::Area::new(egui::Id::new("hz_content_search_hint"))
                        .order(egui::Order::Tooltip)
                        .interactable(false)
                        .fixed_pos(egui::pos2(x, y))
                        .show(&ctx_clone, |ui| {
                            theme::menu_frame(pal).show(ui, |ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::NeedKeywordFirst))
                                        .size(12.0)
                                        .color(pal.warn),
                                );
                            });
                        });
                }
            }
        }
    }

    pub(super) fn render_filter_help_popup(
        &mut self,
        ctx: &Context,
        ui: &mut Ui,
        pal: &theme::Palette,
        lang: Language,
        bar_rect: Option<egui::Rect>,
        help_toggled: bool,
    ) {
        let help_id = ui.make_persistent_id("filter_help_toggle");
        // Search syntax help popup
        if self.show_filter_help {
            if let Some(rect) = bar_rect {
                let ctx_clone = ctx.clone();
                let help_frame = theme::menu_frame(pal).inner_margin(egui::Margin::same(14));
                let area_resp = egui::Area::new(help_id)
                    .order(egui::Order::Foreground)
                    .fixed_pos(rect.left_bottom() + egui::vec2(0.0, 6.0))
                    .show(&ctx_clone, |ui| {
                        help_frame.show(ui, |ui| {
                            ui.set_width(340.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::EverythingSyntaxTitle))
                                        .strong()
                                        .color(pal.text),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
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
                                            self.show_filter_help = false;
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            egui::Grid::new("filter_help_grid")
                                .num_columns(2)
                                .max_col_width(200.0)
                                .spacing([14.0, 5.0])
                                .show(ui, |ui| {
                                    ui.monospace(" ");
                                    ui.label(tr(lang, Msg::SyntaxAllOfEx));
                                    ui.end_row();
                                    ui.monospace("|");
                                    ui.label(tr(lang, Msg::SyntaxAnyOfEx));
                                    ui.end_row();
                                    ui.monospace("! or -");
                                    ui.label(tr(lang, Msg::SyntaxExcludeEx));
                                    ui.end_row();
                                    ui.monospace("*  ?");
                                    ui.label(tr(lang, Msg::SyntaxWildcardEx));
                                    ui.end_row();
                                    ui.monospace("\"phrase\"");
                                    ui.label(tr(lang, Msg::SyntaxPhraseEx));
                                    ui.end_row();
                                    ui.monospace("ext:");
                                    ui.label(tr(lang, Msg::SyntaxExtEx));
                                    ui.end_row();
                                    ui.monospace("file: / folder:");
                                    ui.label(tr(lang, Msg::SyntaxFileFolder));
                                    ui.end_row();
                                    ui.monospace("size:");
                                    ui.label(tr(lang, Msg::SyntaxSizeEx));
                                    ui.end_row();
                                    ui.monospace("pisize:");
                                    ui.label(tr(lang, Msg::SyntaxCompressedSizeEx));
                                    ui.end_row();
                                    ui.monospace("dm: / dc: / da:");
                                    ui.label(tr(lang, Msg::SyntaxDateEx));
                                    ui.end_row();
                                    ui.monospace("path:");
                                    ui.label(tr(lang, Msg::SyntaxFullPathEx));
                                    ui.end_row();
                                });
                        });
                    });
                let clicked_outside = !help_toggled
                    && ctx.input(|i| i.pointer.any_click())
                    && ctx
                        .input(|i| i.pointer.latest_pos())
                        .map(|pos| !area_resp.response.rect.contains(pos) && !rect.contains(pos))
                        .unwrap_or(false);
                if (!help_toggled && ctx.input(|i| i.key_pressed(Key::Escape))) || clicked_outside {
                    self.show_filter_help = false;
                }
            }
        }
    }

    pub(super) fn render_search_options_popup(
        &mut self,
        ctx: &Context,
        ui: &mut Ui,
        pal: &theme::Palette,
        lang: Language,
        filter_rect: Option<egui::Rect>,
        filter_toggled: bool,
    ) {
        // Search scope & filter popup (anchored to scope button)
        if self.show_search_opts {
            if let Some(rect) = filter_rect {
                let ctx_clone = ctx.clone();
                let popup = theme::menu_frame(pal).inner_margin(egui::Margin::symmetric(18, 16));
                let popup_w = 472.0;
                let screen = ctx.screen_rect();
                let x = (rect.right() - popup_w).clamp(
                    screen.left() + 8.0,
                    (screen.right() - popup_w - 8.0).max(8.0),
                );
                let y = (rect.bottom() + 8.0).min(screen.bottom() - 280.0);
                let area_resp = egui::Area::new(ui.make_persistent_id("adv_filter_popup"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(x, y))
                    .show(&ctx_clone, |ui| {
                        popup.show(ui, |ui| {
                            ui.set_width((popup_w - 36.0).max(200.0));
                            // Scope section: segmented control + shortcut hints.
                            ui.label(
                                RichText::new(tr(lang, Msg::SearchScopeLabel))
                                    .size(11.0)
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            let scope_idx = match self.search_scope {
                                SearchScope::Folder => 0,
                                SearchScope::Subfolders => 1,
                                SearchScope::Archive => 2,
                            };
                            if let Some(i) = theme::scope_segment(
                                ui,
                                pal,
                                scope_idx,
                                [
                                    theme::Icon::Folder,
                                    theme::Icon::ScopeSubfolders,
                                    theme::Icon::ArchiveBox,
                                ],
                                [
                                    tr(lang, Msg::ScopeFolder),
                                    tr(lang, Msg::ScopeSubfolders),
                                    tr(lang, Msg::ScopeArchive),
                                ],
                                [
                                    tr(lang, Msg::ScopeHintFolder),
                                    tr(lang, Msg::ScopeHintSubfolders),
                                    tr(lang, Msg::ScopeHintArchive),
                                ],
                            ) {
                                let scope = match i {
                                    0 => SearchScope::Folder,
                                    1 => SearchScope::Subfolders,
                                    _ => SearchScope::Archive,
                                };
                                if self.search_scope != scope {
                                    self.search_scope = scope;
                                    self.rebuild_filter_and_sort();
                                }
                            }
                            ui.add_space(12.0);
                            // Filters section: type / size / date dropdown pills.
                            ui.label(
                                RichText::new(tr(lang, Msg::FilterCriteriaLabel))
                                    .size(11.0)
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            let mut changed = false;
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let type_val = match self.filter_type {
                                    EntryTypeFilter::All => "All",
                                    EntryTypeFilter::FilesOnly => "FilesOnly",
                                    EntryTypeFilter::FoldersOnly => "FoldersOnly",
                                };
                                let type_opts: [(&str, &str); 3] = [
                                    ("All", tr(lang, Msg::FilterTypeAll)),
                                    ("FilesOnly", tr(lang, Msg::FilterTypeFiles)),
                                    ("FoldersOnly", tr(lang, Msg::FilterTypeFolders)),
                                ];
                                if let Some(v) = theme::filter_dropdown(
                                    ui,
                                    pal,
                                    "sf_type",
                                    tr(lang, Msg::TypeLabel),
                                    &type_opts,
                                    "All",
                                    type_val,
                                ) {
                                    self.filter_type = match v {
                                        "FilesOnly" => EntryTypeFilter::FilesOnly,
                                        "FoldersOnly" => EntryTypeFilter::FoldersOnly,
                                        _ => EntryTypeFilter::All,
                                    };
                                    changed = true;
                                }
                                let size_opts: [(&str, &str); 4] = [
                                    ("", tr(lang, Msg::FilterSizeAny)),
                                    ("size:>1mb", tr(lang, Msg::FilterSizeLarge)),
                                    ("size:100kb-1mb", tr(lang, Msg::FilterSizeMid)),
                                    ("size:<100kb", tr(lang, Msg::FilterSizeSmall)),
                                ];
                                if let Some(v) = theme::filter_dropdown(
                                    ui,
                                    pal,
                                    "sf_size",
                                    tr(lang, Msg::SizeLabel),
                                    &size_opts,
                                    "",
                                    &self.sf_size,
                                ) {
                                    if v != self.sf_size {
                                        self.sf_size = v.to_string();
                                        changed = true;
                                    }
                                }
                                let date_opts: [(&str, &str); 4] = [
                                    ("", tr(lang, Msg::FilterDateAny)),
                                    ("dm:today", tr(lang, Msg::FilterDateToday)),
                                    ("dm:thisweek", tr(lang, Msg::FilterDateWeek)),
                                    ("dm:thismonth", tr(lang, Msg::FilterDateMonth)),
                                ];
                                if let Some(v) = theme::filter_dropdown(
                                    ui,
                                    pal,
                                    "sf_date",
                                    tr(lang, Msg::DateLabel),
                                    &date_opts,
                                    "",
                                    &self.sf_date,
                                ) {
                                    if v != self.sf_date {
                                        self.sf_date = v.to_string();
                                        changed = true;
                                    }
                                }
                            });
                            if changed {
                                self.rebuild_filter_and_sort();
                            }
                        });
                    });
                let clicked_outside = !filter_toggled
                    && ctx.input(|i| i.pointer.any_click())
                    && ctx
                        .input(|i| i.pointer.latest_pos())
                        .map(|pos| !area_resp.response.rect.contains(pos) && !rect.contains(pos))
                        .unwrap_or(false);
                let escaped = !filter_toggled && ctx.input(|i| i.key_pressed(Key::Escape));
                if clicked_outside || escaped {
                    self.show_search_opts = false;
                    // Reset the filter dropdowns' open state so the next
                    // time the popup opens, no menu is left expanded.
                    for dd in ["sf_type", "sf_size", "sf_date"] {
                        ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new(dd).with("open")));
                    }
                }
            }
        }
    }
}
