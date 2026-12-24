//! HyperZip UI layer (egui / eframe).
//!
//! All visual components live in this folder for easy customization:
//! - mod.rs        — Main window layout (toolbar, status bar, sidebar, central panel)
//! - dialogs.rs    — Modal dialogs (Compress, Hash, Recovery, Vault, Settings, Password)
//! - quick_task.rs — Compact progress window for Explorer right-click quick actions
//! - table.rs      — 1M-entry virtual-scrolling archive entry table
//! - preview.rs    — Built-in lightweight previewer (code, JSON, Markdown, images, Hex)
//! - fonts.rs      — System CJK & UI font loader

pub mod dialogs;
pub mod fonts;
pub mod i18n;
pub mod preview;
pub mod queue_panel;
pub mod quick_task;
pub mod table;
pub mod theme;

use crate::app::*;
use hyperzip_core::config::Language;
use i18n::{tr, Msg};

#[derive(Clone, Copy)]
enum AdvTopAction {
    Diff,
    AddFiles,
    AddFolder,
    Hash,
    ExtractQueue,
    Repack,
    Recovery,
}

/// 面包屑中的一个路径段：可点击的文本标签，悬停时显示手型光标与下划线高亮。
fn crumb_label(ui: &mut Ui, pal: &theme::Palette, text: &str, is_root: bool) -> egui::Response {
    let mut rich = RichText::new(text).size(12.5);
    rich = if is_root {
        rich.strong().color(pal.text)
    } else {
        rich.color(pal.text_muted)
    };
    let resp = ui
        .add(egui::Label::new(rich).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().line_segment(
            [resp.rect.left_bottom(), resp.rect.right_bottom()],
            egui::Stroke::new(1.0_f32, pal.accent),
        );
    }
    resp
}

impl HyperZipApp {
    pub(crate) fn render_main_ui(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let dark = self.is_dark();
        let pal = theme::palette(&self.config, dark, self.translucent_active);
        if self.show_preview {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.close_preview();
            } else if !ctx.wants_keyboard_input() {
                if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
                    self.preview_adjacent_entry(ctx, -1);
                } else if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
                    self.preview_adjacent_entry(ctx, 1);
                }
            }
        } else if !ctx.wants_keyboard_input()
            && self.dialog == ActiveDialog::None
            && self.pending_risk_entry.is_none()
            && self.pending_readonly_drop.is_none()
        {
            if ctx.input(|i| i.key_pressed(Key::Space) || i.key_pressed(Key::Enter)) {
                if let Some(row) = self.last_selected_row {
                    self.preview_entry(ctx, row);
                }
            }
            if ctx.input(|i| i.key_pressed(Key::Delete))
                && !self.selected_indices.is_empty()
                && !self.busy
            {
                self.delete_selected_entries();
            }
        }

        let mut adv_action: Option<AdvTopAction> = None;

        // ======================== TOP TOOLBAR ========================
        let toolbar_resp = egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .fill(pal.surface)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(12, 7)),
            )
            .show(ctx, |ui| {
                let mut adv_rect: Option<egui::Rect> = None;
                let mut adv_toggled = false;
                let mut filter_rect: Option<egui::Rect> = None;
                let mut filter_toggled = false;
                let mut content_search_btn_rect: Option<egui::Rect> = None;
                let mut bar_rect: Option<egui::Rect> = None;
                let mut help_toggled = false;
                let mut search_focused = false;
                let mut encoding_changed: Option<EncodingChoice> = None;
                let help_id = ui.make_persistent_id("filter_help_toggle");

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
                    brand + 8.0 + sp * 4.0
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

                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnNew)).primary())
                        .clicked()
                    {
                        self.dialog = ActiveDialog::Compress;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnOpen))).clicked() {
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
                        &pal,
                        theme::Btn::new(tr(lang, Msg::BtnExtract))
                            .enabled(has_archive && !self.busy),
                    )
                    .on_hover_text(if smart_extract {
                        tr(lang, Msg::BtnExtractHoverSmart)
                    } else {
                        tr(lang, Msg::BtnExtractHover)
                    });
                    if extract_resp.clicked() {
                        self.extract_interactive(smart_extract);
                    }

                    let adv_resp =
                        theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnAdvanced)).active(self.menu_advanced_open));
                    if adv_resp.clicked() {
                        self.menu_advanced_open = !self.menu_advanced_open;
                        adv_toggled = true;
                    }
                    adv_rect = Some(adv_resp.rect);

                    if right_inline {
                        self.render_toolbar_right(ui, &pal, &mut encoding_changed);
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
                            self.render_toolbar_right(ui, &pal, &mut encoding_changed);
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
                                theme::menu_frame(&pal).show(ui, |ui| {
                                    ui.set_min_width(224.0);
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuDiffPatch)).clicked()
                                    {
                                        adv_action = Some(AdvTopAction::Diff);
                                    }
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuAddFiles)).clicked()
                                    {
                                        adv_action = Some(AdvTopAction::AddFiles);
                                    }
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuAddFolder)).clicked()
                                    {
                                        adv_action = Some(AdvTopAction::AddFolder);
                                    }
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuHashManifest)).clicked() {
                                        adv_action = Some(AdvTopAction::Hash);
                                    }
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuEnqueueExtract)).clicked() {
                                        adv_action = Some(AdvTopAction::ExtractQueue);
                                    }
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuRepack)).clicked() {
                                        adv_action = Some(AdvTopAction::Repack);
                                    }
                                    if theme::menu_item(ui, &pal, tr(lang, Msg::MenuPar2Recovery)).clicked() {
                                        adv_action = Some(AdvTopAction::Recovery);
                                    }
                                });
                            });
                        let clicked_outside = !adv_toggled
                            && adv_action.is_none()
                            && ctx.input(|i| i.pointer.any_click())
                            && ctx
                                .input(|i| i.pointer.latest_pos())
                                .map(|pos| {
                                    !area_resp.response.rect.contains(pos) && !rect.contains(pos)
                                })
                                .unwrap_or(false);
                        let escaped = !adv_toggled && ctx.input(|i| i.key_pressed(Key::Escape));
                        if adv_action.is_some() || clicked_outside || escaped {
                            self.menu_advanced_open = false;
                        }
                    }
                }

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
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let scope_resp = theme::opts_button(
                                        ui,
                                        &pal,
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

                                    let can_search =
                                        self.current_path.is_some() && !self.entries.is_empty();
                                    let cs_resp = theme::opts_button(
                                        ui,
                                        &pal,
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
                                        let q = if self
                                            .search_query
                                            .contains(|c: char| !c.is_whitespace())
                                        {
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
                                            &pal,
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
                                            RichText::new(tr(lang, Msg::ScanProgress)
                                                .replace("{done}", &self.content_search_scanned.to_string())
                                                .replace("{total}", &self.content_search_total.to_string()))
                                            .small()
                                            .color(pal.text_muted),
                                        );
                                    }

                                    if self.filter_progress {
                                        ui.spinner();
                                    }

                                    let help = theme::opts_button(
                                        ui,
                                        &pal,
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
                                            &pal,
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
                                },
                            );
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
                                    theme::menu_frame(&pal).show(ui, |ui| {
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

                if let Some(new_enc) = encoding_changed {
                    self.encoding = new_enc;
                    self.config.default_encoding = self.encoding;
                    let _ = self.config.save();
                    self.redecode_current_archive();
                }

                // Search syntax help popup
                if self.show_filter_help {
                    if let Some(rect) = bar_rect {
                        let ctx_clone = ctx.clone();
                        let help_frame =
                            theme::menu_frame(&pal).inner_margin(egui::Margin::same(14));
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
                                                    &pal,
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
                                .map(|pos| {
                                    !area_resp.response.rect.contains(pos) && !rect.contains(pos)
                                })
                                .unwrap_or(false);
                        if !help_toggled && ctx.input(|i| i.key_pressed(Key::Escape)) {
                            self.show_filter_help = false;
                        } else if clicked_outside {
                            self.show_filter_help = false;
                        }
                    }
                }

                // Search scope & filter popup (anchored to scope button)
                if self.show_search_opts {
                    if let Some(rect) = filter_rect {
                        let ctx_clone = ctx.clone();
                        let popup = theme::menu_frame(&pal)
                            .inner_margin(egui::Margin::symmetric(18, 16));
                        let popup_w = 472.0;
                        let screen = ctx.screen_rect();
                        let x = (rect.right() - popup_w).clamp(
                            screen.left() + 8.0,
                            (screen.right() - popup_w - 8.0).max(8.0),
                        );
                        let y = (rect.bottom() + 8.0).min(screen.bottom() - 280.0);
                        let area_resp = egui::Area::new(
                            ui.make_persistent_id("adv_filter_popup"),
                        )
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
                                    &pal,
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
                                        &pal,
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
                                        &pal,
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
                                        &pal,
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
                                .map(|pos| {
                                    !area_resp.response.rect.contains(pos) && !rect.contains(pos)
                                })
                                .unwrap_or(false);
                        let escaped = !filter_toggled && ctx.input(|i| i.key_pressed(Key::Escape));
                        if clicked_outside || escaped {
                            self.show_search_opts = false;
                            // Reset the filter dropdowns' open state so the next
                            // time the popup opens, no menu is left expanded.
                            for dd in ["sf_type", "sf_size", "sf_date"] {
                                ctx.data_mut(|d| {
                                    d.remove_temp::<bool>(egui::Id::new(dd).with("open"))
                                });
                            }
                        }
                    }
                }

            });
        // Standard `.hz-toolbar { border-bottom }`: single hairline at the
        // panel's bottom edge (below the search row).
        let tbrect = toolbar_resp.response.rect;
        ctx.layer_painter(egui::LayerId::background())
            .line_segment(
                [
                    egui::pos2(tbrect.left(), tbrect.bottom() - 0.5),
                    egui::pos2(tbrect.right(), tbrect.bottom() - 0.5),
                ],
                egui::Stroke::new(1.0_f32, pal.border),
            );

        if let Some(act) = adv_action {
            self.handle_adv_top_action(act);
        }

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
                        ui.label(RichText::new(tr(lang, Msg::ContentSearchTitle)).strong().color(pal.text));
                        if !self.content_query.is_empty() {
                            ui.label(
                                RichText::new(tr(lang, Msg::ContentSearchKeyword)
                                    .replace("{query}", &self.content_query))
                                    .color(pal.text_muted),
                            );
                        }
                        ui.label(
                            RichText::new(tr(lang, Msg::ContentSearchHitCount)
                                .replace("{n}", &self.content_search_hits.len().to_string()))
                            .color(pal.text_muted),
                        );
                        if self.content_search_active {
                            ui.spinner();
                            ui.label(RichText::new(tr(lang, Msg::ContentSearchScanning)).color(pal.text_muted));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCloseSmall))).clicked() {
                                self.content_search_active = false;
                                self.content_search_hits.clear();
                                self.content_search_done = false;
                            }
                        });
                    });
                    let (line, _) =
                        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                    ui.painter().rect_filled(line, 0.0, pal.border);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let mut preview_idx: Option<usize> = None;
                        for hit in &self.content_search_hits {
                            ui.horizontal(|ui| {
                                if theme::btn(
                                    ui,
                                    &pal,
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
                                    RichText::new(&hit.snippet)
                                        .small()
                                        .color(pal.text_subtle),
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

        // ======================== STATUS BAR ========================
        let status_resp = egui::TopBottomPanel::bottom("statusbar")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .fill(pal.surface)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(16, 6)),
            )
            .show(ctx, |ui| {
                ui.set_min_height(36.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(36.0);
                    let core_pills = [
                        (CoreMode::EOnly, tr(lang, Msg::CoreModeEOnly)),
                        (CoreMode::POnly, tr(lang, Msg::CoreModePOnly)),
                        (CoreMode::All, tr(lang, Msg::CoreModeAll)),
                    ];
                    let spacing = ui.spacing().item_spacing.x;
                    let pills_w = core_pills
                        .iter()
                        .map(|(_, label)| theme::pill_size(ui, label).x)
                        .sum::<f32>()
                        + spacing * (core_pills.len().saturating_sub(1) as f32);
                    let left_w = (ui.available_width() - pills_w - spacing).max(0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_max_width(left_w);
                            if self.busy {
                                ui.spinner();
                                if let Some(ref p) = self.progress {
                                    let fraction = (p.percent / 100.0).clamp(0.0, 1.0);
                                    let (track_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(160.0, 7.0),
                                        egui::Sense::hover(),
                                    );
                                    let track_radius = egui::CornerRadius::same(4);
                                    ui.painter().rect_filled(track_rect, track_radius, pal.border);
                                    if fraction > 0.0 {
                                        let fill_rect = egui::Rect::from_min_size(
                                            track_rect.min,
                                            egui::vec2(
                                                track_rect.width() * fraction,
                                                track_rect.height(),
                                            ),
                                        );
                                        ui.painter().rect_filled(fill_rect, track_radius, pal.accent);
                                    }
                                    let vol_hint = if p.total_volumes > 1 && p.current_volume > 0 {
                                        tr(lang, Msg::VolumeNofM)
                                            .replace("{cur}", &p.current_volume.to_string())
                                            .replace("{total}", &p.total_volumes.to_string())
                                    } else {
                                        String::new()
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{:.1}% · {:.1} MB/s{}",
                                            p.percent,
                                            p.speed_bytes_per_sec / (1024.0 * 1024.0),
                                            vol_hint
                                        ))
                                        .small()
                                        .color(pal.text_muted),
                                    );
                                }
                                ui.add(
                                    egui::Label::new(RichText::new(&self.busy_label).color(pal.text))
                                        .truncate(),
                                );
                                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancelSmallInline)).small()).clicked() {
                                    self.cancel_token.cancel();
                                }
                            } else {
                                let color = if self.status_is_error {
                                    pal.danger
                                } else {
                                    pal.text_muted
                                };
                                ui.add(
                                    egui::Label::new(RichText::new(&self.status_message).color(color))
                                        .truncate(),
                                );
                            }
                        },
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for (mode, label) in core_pills {
                            let active = self.config.default_core_mode == mode;
                            if theme::pill(ui, &pal, label, active)
                                .on_hover_text(tr(lang, Msg::CpuSchedTip))
                                .clicked()
                            {
                                self.config.default_core_mode = mode;
                                let _ = self.config.save();
                            }
                        }
                    });
                });
            });
        // Standard `.hz-status { border-top }`: a single hairline pinned to
        // the very top edge of the status bar.
        let srect = status_resp.response.rect;
        ctx.layer_painter(egui::LayerId::background())
            .line_segment(
                [
                    egui::pos2(srect.left(), srect.top() + 0.5),
                    egui::pos2(srect.right(), srect.top() + 0.5),
                ],
                egui::Stroke::new(1.0_f32, pal.border),
            );

        // ======================== RISK PANEL ========================
        if self.risk_panel_open && self.risk_report.is_some() {
            self.render_risk_panel(ctx, &pal);
        }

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
                if self.current_path.is_some()
                    && (self.health_scanning
                        || self.health_report.is_some()
                        || self.health_error.is_some())
                {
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
                                    ui.label(
                                        RichText::new(label).size(13.0).color(pal.text_muted),
                                    );
                                });
                            },
                        );
                    } else {
                        self.render_empty_state(ui, &pal, lang);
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
                                RichText::new(tr(lang, Msg::EntryCountLine)
                                    .replace("{cur}", &self.filtered_indices.len().to_string())
                                    .replace("{total}", &info.entry_count.to_string())
                                    .replace("{orig}", &fmt_bytes(info.total_uncompressed))
                                    .replace("{arch}", &fmt_bytes(info.archive_size)))
                                .color(pal.text_muted),
                            );
                            if info.has_encrypted_entries {
                                ui.colored_label(pal.accent, tr(lang, Msg::AesEncrypted));
                            }
                            if info.is_split {
                                ui.colored_label(pal.accent, tr(lang, Msg::VolumeLabel)
                                    .replace("{count}", &info.volume_count.to_string()));
                            }
                            if info.has_recovery_record {
                                ui.colored_label(pal.ok, tr(lang, Msg::HasRecoveryRecord));
                            }
                            if let Some(ref c) = info.comment {
                                ui.label(
                                    RichText::new(tr(lang, Msg::ArchiveComment).replace("{c}", c)).color(pal.text_subtle),
                                );
                            }
                            // 可写归档允许编辑注释（复用通用 prompt 弹窗）。
                            let cur_comment = info.comment.clone().unwrap_or_default();
                            let comment_editable = !info.format.is_readonly_container();
                            if comment_editable
                                && theme::opts_button(
                                    ui,
                                    &pal,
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
                        theme::settings_divider(ui, &pal);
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
                                            &pal,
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
                                            &pal,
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

                    self.render_archive_toolbar(ui, &pal, lang);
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
                            egui::pos2(
                                (x + seg_w).clamp(rect.left(), rect.right()),
                                rect.bottom(),
                            ),
                        );
                        if seg.width() > 0.5 {
                            painter.rect_filled(seg, 1.0, pal.accent);
                        }
                    }
                });
            });

        // ======================== MODAL DIALOGS ========================
        self.render_dialogs(ctx);
        self.render_adv_search_modal(ctx, &pal, lang);
        self.render_repack_modal(ctx, &pal);

        // ======================== QUEUE PANEL ========================
        self.render_queue_panel(ctx);
    }

    fn extract_interactive(&mut self, smart_extract: bool) {
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let only_selected = !self.selected_indices.is_empty();
        let mut target_dir = dir.clone();
        let mut proceed = true;
        if !smart_extract && !only_selected {
            if let Some(ref arc) = self.current_path {
                let summary = hyperzip_core::formats::summarize_archive_root(&self.entries);
                let on_desktop = is_desktop_dir(&dir);
                let lang = self.config.language;
                if summary.top_level_count > 1 || on_desktop {
                    let stem = hyperzip_core::formats::smart_archive_stem(arc);
                    let desktop_note = if on_desktop { tr(lang, Msg::DesktopNoteInline) } else { "" };
                    let desc = tr(lang, Msg::SmartExtractPrompt)
                        .replace("{total}", &summary.top_level_count.to_string())
                        .replace("{files}", &summary.total_files.to_string())
                        .replace("{dirs}", &summary.total_dirs.to_string())
                        .replace("{note}", desktop_note)
                        .replace("{folder}", &stem);
                    match rfd::MessageDialog::new()
                        .set_title(tr(lang, Msg::SmartExtractTitle))
                        .set_description(&desc)
                        .set_buttons(rfd::MessageButtons::YesNoCancel)
                        .show()
                    {
                        rfd::MessageDialogResult::Yes => {
                            target_dir = dir.join(stem);
                        }
                        rfd::MessageDialogResult::No => {}
                        _ => {
                            proceed = false;
                        }
                    }
                }
            }
        }
        if proceed {
            self.run_extract(target_dir, smart_extract, only_selected);
        }
    }

    /// Selected entry paths with every descendant of selected folders expanded.
    fn selected_entries_expanded(&self) -> Vec<String> {
        let selected_prefixes: Vec<String> = self
            .selected_indices
            .iter()
            .filter_map(|&idx| self.entries.get(idx))
            .filter(|e| e.is_dir)
            .map(|e| format!("{}/", e.path.trim_end_matches('/')))
            .collect();
        self.entries
            .iter()
            .enumerate()
            .filter(|(idx, e)| {
                self.selected_indices.contains(idx)
                    || selected_prefixes.iter().any(|p| e.path.starts_with(p))
            })
            .map(|(_, e)| e.path.clone())
            .collect()
    }

    fn extract_selected_interactive(&mut self) {
        if self.busy {
            return;
        }
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let selected = self.selected_entries_expanded();
        if selected.is_empty() {
            self.status_message = tr(self.config.language, Msg::NoExtractableEntries).to_string();
            self.status_is_error = true;
            return;
        }
        let Some(dest) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let smart = self.config.smart_extract_enabled;
        self.run_extract_for(archive_path, dest, smart, selected);
    }

    fn add_paths_to_current_archive(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let Some(arc) = self.current_path.clone() else {
            return;
        };
        self.modify_archive_async(arc, paths, Vec::new(), None);
    }

    fn add_files_interactive(&mut self) {
        if let Some(files) = rfd::FileDialog::new().pick_files() {
            self.add_paths_to_current_archive(files);
        }
    }

    fn add_folder_interactive(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.add_paths_to_current_archive(vec![dir]);
        }
    }

    fn delete_selected_entries(&mut self) {
        if self.busy {
            return;
        }
        if self.current_path.is_none() {
            return;
        }
        let to_del = self.selected_entries_expanded();
        if to_del.is_empty() {
            return;
        }
        // 与标准版一致：删除前先弹确认框（数量 + 明确提示不可撤销）。
        let lang = self.config.language;
        self.confirm_modal = Some(ConfirmState {
            title: tr(lang, Msg::DeleteEntriesConfirmTitle).to_string(),
            message: tr(lang, Msg::DeleteEntriesConfirmBody)
                .replace("{count}", &to_del.len().to_string()),
            action: ConfirmAction::DeleteEntries(to_del),
        });
    }

    fn queue_extract_interactive(&mut self) {
        let archive = if let Some(p) = self.current_path.clone() {
            p
        } else {
            let Some(p) = rfd::FileDialog::new()
                .add_filter(
                    tr(self.config.language, Msg::CategoryArchivesImages),
                    hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                )
                .pick_file()
            else {
                return;
            };
            p
        };
        let Some(dest) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let selected_entries: Vec<String> = if self.current_path.as_ref() == Some(&archive) {
            self.selected_indices
                .iter()
                .filter_map(|&idx| self.entries.get(idx).map(|e| e.path.clone()))
                .collect()
        } else {
            Vec::new()
        };
        let smart = self.config.smart_extract_enabled;
        let mut opts = self.extract_options_for(
            smart,
            selected_entries,
            self.conflict_policy(),
            false,
        );
        // Ask-before-overwrite must be resolved *before* the task enters the queue.
        if matches!(
            self.config.extract_conflict_policy,
            hyperzip_core::config::ExtractConflictPolicy::Ask
        ) {
            if let Some((count, conflicts)) =
                self.scan_extract_conflicts(&archive, &dest, smart, &opts.selected_entries)
            {
                if count > 0 {
                    self.conflict_remember = false;
                    self.pending_conflict = Some(PendingExtractConflict {
                        archive_path: archive,
                        dest,
                        smart,
                        selected_entries: opts.selected_entries.clone(),
                        count,
                        conflicts,
                        to_queue: true,
                        extract_opts: Some(opts),
                    });
                    self.dialog = ActiveDialog::ExtractConflict;
                    return;
                }
                opts.overwrite_policy = OverwritePolicy::Overwrite;
            }
        }
        let name = archive
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| archive.display().to_string());
        self.enqueue(QueueOp::Extract {
            archive_path: archive,
            dest,
            opts,
        });
        self.queue_panel_open = true;
        self.status_message = tr(self.config.language, Msg::EnqueueExtractDone)
            .replace("{name}", &name);
        self.status_is_error = false;
    }

    fn handle_adv_top_action(&mut self, action: AdvTopAction) {
        match action {
            AdvTopAction::Diff => {
                if let Some(p) = self.current_path.clone() {
                    if self.diff_base.trim().is_empty() {
                        self.diff_base = p.to_string_lossy().into_owned();
                    }
                }
                self.dialog = ActiveDialog::Diff;
            }
            AdvTopAction::AddFiles => self.add_files_interactive(),
            AdvTopAction::AddFolder => self.add_folder_interactive(),
            AdvTopAction::Hash => self.dialog = ActiveDialog::Hash,
            AdvTopAction::ExtractQueue => self.queue_extract_interactive(),
            AdvTopAction::Repack => {
                if self.current_path.is_some() {
                    // 与标准版一致：Repack 默认目标格式为 ZIP。
                    self.repack_format_7z = false;
                    self.repack_modal_open = true;
                } else {
                    self.status_message = tr(self.config.language, Msg::NeedArchiveFirst).to_string();
                    self.status_is_error = true;
                }
            }
            AdvTopAction::Recovery => self.dialog = ActiveDialog::Recovery,
        }
    }

    fn build_adv_query(&self) -> String {
        fn size_expr(
            prefix: &str,
            op: &str,
            v1: &str,
            u1: &str,
            v2: &str,
            u2: &str,
        ) -> Option<String> {
            let op = op.trim();
            let v1 = v1.trim();
            if op.is_empty() || v1.is_empty() {
                return None;
            }
            let u1 = if u1.is_empty() { "mb" } else { u1 };
            if op == ".." {
                let v2 = v2.trim();
                if v2.is_empty() {
                    return None;
                }
                let u2 = if u2.is_empty() { "mb" } else { u2 };
                return Some(format!("{prefix}:{v1}{u1}..{v2}{u2}"));
            }
            Some(format!("{prefix}:{op}{v1}{u1}"))
        }

        let a = &self.adv;
        let mut parts: Vec<String> = Vec::new();
        for w in a.include.split_whitespace() {
            parts.push(w.to_string());
        }
        let phrase = a.phrase.trim();
        if !phrase.is_empty() {
            parts.push(format!("\"{}\"", phrase.replace('"', "")));
        }
        for w in a.exclude.split_whitespace() {
            parts.push(format!("!{w}"));
        }
        let ext_clean = a
            .ext
            .trim()
            .replace([',', ' '], ";")
            .split(';')
            .map(|s| s.trim().trim_start_matches('.'))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(";");
        if !ext_clean.is_empty() {
            parts.push(format!("ext:{ext_clean}"));
        }
        if !a.path.trim().is_empty() {
            parts.push(format!("path:{}", a.path.trim().trim_matches(['/', '\\'])));
        }
        if let Some(expr) = size_expr(
            "size",
            &a.size_op,
            &a.size_val,
            &a.size_unit,
            &a.size_val2,
            &a.size_unit2,
        ) {
            parts.push(expr);
        }
        if let Some(expr) = size_expr(
            "pisize",
            &a.pisize_op,
            &a.pisize_val,
            &a.pisize_unit,
            &a.pisize_val2,
            &a.pisize_unit2,
        ) {
            parts.push(expr);
        }
        let dm = match a.date_mode.as_str() {
            "today" | "yesterday" | "thisweek" | "lastweek" | "thismonth" | "lastmonth"
            | "thisyear" | "lastyear" => a.date_mode.clone(),
            "custom" => {
                let f = a.date_from.trim();
                let t = a.date_to.trim();
                if !f.is_empty() && !t.is_empty() {
                    format!("{f}..{t}")
                } else if !f.is_empty() {
                    f.to_string()
                } else if !t.is_empty() {
                    format!("..{t}")
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        };
        if !dm.is_empty() {
            parts.push(format!("dm:{dm}"));
        }
        for tok in &a.extra_tokens {
            let tok = tok.trim();
            if !tok.is_empty() {
                parts.push(tok.to_string());
            }
        }
        parts.join(" ")
    }

    fn render_adv_search_modal(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) {
        if !self.adv_search_open {
            return;
        }
        let mut do_apply = false;
        let mut do_reset = false;
        let mut do_close = false;
        theme::modal_shell(ctx, "hz_dialog_adv_search", pal, 620.0, |ui| {
                ui.set_min_width(592.0);
                if theme::modal_header(ui, pal, tr(lang, Msg::AdvSearchTitle), tr(lang, Msg::BtnClose)) {
                    do_close = true;
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr(lang, Msg::AdvSearchDesc))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(470.0)
                    .show(ui, |ui| {
                        egui::Grid::new("adv_search_grid")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                let label_color = pal.text_muted;
                                ui.label(RichText::new(tr(lang, Msg::AdvIncludeKeywords)).size(12.5).color(label_color));
                                ui.add(
                                    theme::text_input(&mut self.adv.include)
                                        .desired_width(430.0)
                                        .hint_text(tr(lang, Msg::AdvIncludeHint)),
                                );
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvPhrase)).size(12.5).color(label_color));
                                ui.add(
                                    theme::text_input(&mut self.adv.phrase)
                                        .desired_width(430.0)
                                        .hint_text(tr(lang, Msg::AdvPhraseHint)),
                                );
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvExclude)).size(12.5).color(label_color));
                                ui.add(
                                    theme::text_input(&mut self.adv.exclude)
                                        .desired_width(430.0)
                                        .hint_text(tr(lang, Msg::AdvExcludeHint)),
                                );
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvExtension)).size(12.5).color(label_color));
                                ui.vertical(|ui| {
                                    ui.add(
                                        theme::text_input(&mut self.adv.ext)
                                            .desired_width(430.0)
                                            .hint_text(tr(lang, Msg::AdvExtHint)),
                                    );
                                    ui.add_space(2.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for (label, exts) in [
                                            (tr(lang, Msg::AdvPresetImage), "png;jpg;jpeg;gif;webp;bmp;svg"),
                                            (tr(lang, Msg::AdvPresetDoc), "pdf;doc;docx;xls;xlsx;ppt;pptx;txt;md"),
                                            (tr(lang, Msg::AdvPresetCode), "rs;js;ts;py;go;c;cpp;h;java;json;toml;yaml"),
                                            (tr(lang, Msg::AdvPresetMedia), "mp4;mkv;avi;mov;mp3;flac;wav;ogg"),
                                            (tr(lang, Msg::AdvPresetArchive), "zip;7z;rar;tar;gz;zst;xz;bz2;iso"),
                                        ] {
                                            if theme::pill(ui, pal, label, self.adv.ext == exts)
                                                .clicked()
                                            {
                                                self.adv.ext = exts.to_string();
                                            }
                                        }
                                    });
                                });
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvPath)).size(12.5).color(label_color));
                                ui.add(
                                    theme::text_input(&mut self.adv.path)
                                        .desired_width(430.0)
                                        .hint_text(tr(lang, Msg::AdvPathHint)),
                                );
                                ui.end_row();

                                let size_opts = [
                                    ("", tr(lang, Msg::AdvOpAny)),
                                    (">", tr(lang, Msg::AdvOpGt)),
                                    (">=", tr(lang, Msg::AdvOpGte)),
                                    ("<", tr(lang, Msg::AdvOpLt)),
                                    ("<=", tr(lang, Msg::AdvOpLte)),
                                    ("=", tr(lang, Msg::AdvOpEq)),
                                    ("..", tr(lang, Msg::AdvOpRange)),
                                ];
                                let unit_opts = [("b", "B"), ("kb", "KB"), ("mb", "MB"), ("gb", "GB")];

                                ui.label(RichText::new(tr(lang, Msg::AdvOriginalSize)).size(12.5).color(label_color));
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let cur_op = self.adv.size_op.clone();
                                        if let Some(v) = theme::check_dropdown(
                                            ui,
                                            pal,
                                            "adv_size_op",
                                            96.0,
                                            cur_op.as_str(),
                                            &size_opts,
                                        ) {
                                            if v != cur_op {
                                                self.adv.size_op = v.to_string();
                                            }
                                        }
                                        ui.add_enabled(
                                            !self.adv.size_op.is_empty(),
                                            theme::text_input(&mut self.adv.size_val)
                                                .desired_width(78.0)
                                                .hint_text("0"),
                                        );
                                        let cur_u = self.adv.size_unit.clone();
                                        if let Some(v) = theme::check_dropdown(
                                            ui,
                                            pal,
                                            "adv_size_unit",
                                            68.0,
                                            cur_u.as_str(),
                                            &unit_opts,
                                        ) {
                                            if v != cur_u {
                                                self.adv.size_unit = v.to_string();
                                            }
                                        }
                                        if self.adv.size_op == ".." {
                                            ui.label(RichText::new("~").color(pal.text_subtle));
                                            ui.add(
                                                theme::text_input(&mut self.adv.size_val2)
                                                    .desired_width(78.0)
                                                    .hint_text("0"),
                                            );
                                            let cur_u2 = self.adv.size_unit2.clone();
                                            if let Some(v) = theme::check_dropdown(
                                                ui,
                                                pal,
                                                "adv_size_unit2",
                                                68.0,
                                                cur_u2.as_str(),
                                                &unit_opts,
                                            ) {
                                                if v != cur_u2 {
                                                    self.adv.size_unit2 = v.to_string();
                                                }
                                            }
                                        }
                                    });
                                });
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvCompressedSize)).size(12.5).color(label_color));
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let cur_op = self.adv.pisize_op.clone();
                                        if let Some(v) = theme::check_dropdown(
                                            ui,
                                            pal,
                                            "adv_pisize_op",
                                            96.0,
                                            cur_op.as_str(),
                                            &size_opts,
                                        ) {
                                            if v != cur_op {
                                                self.adv.pisize_op = v.to_string();
                                            }
                                        }
                                        ui.add_enabled(
                                            !self.adv.pisize_op.is_empty(),
                                            theme::text_input(&mut self.adv.pisize_val)
                                                .desired_width(78.0)
                                                .hint_text("0"),
                                        );
                                        let cur_u = self.adv.pisize_unit.clone();
                                        if let Some(v) = theme::check_dropdown(
                                            ui,
                                            pal,
                                            "adv_pisize_unit",
                                            68.0,
                                            cur_u.as_str(),
                                            &unit_opts,
                                        ) {
                                            if v != cur_u {
                                                self.adv.pisize_unit = v.to_string();
                                            }
                                        }
                                        if self.adv.pisize_op == ".." {
                                            ui.label(RichText::new("~").color(pal.text_subtle));
                                            ui.add(
                                                theme::text_input(&mut self.adv.pisize_val2)
                                                    .desired_width(78.0)
                                                    .hint_text("0"),
                                            );
                                            let cur_u2 = self.adv.pisize_unit2.clone();
                                            if let Some(v) = theme::check_dropdown(
                                                ui,
                                                pal,
                                                "adv_pisize_unit2",
                                                68.0,
                                                cur_u2.as_str(),
                                                &unit_opts,
                                            ) {
                                                if v != cur_u2 {
                                                    self.adv.pisize_unit2 = v.to_string();
                                                }
                                            }
                                        }
                                    });
                                });
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvDate)).size(12.5).color(label_color));
                                ui.horizontal_wrapped(|ui| {
                                    let date_opts = [
                                        ("", tr(lang, Msg::AdvDateAny)),
                                        ("today", tr(lang, Msg::AdvDateToday)),
                                        ("yesterday", tr(lang, Msg::AdvDateYesterday)),
                                        ("thisweek", tr(lang, Msg::AdvDateThisWeek)),
                                        ("lastweek", tr(lang, Msg::AdvDateLastWeek)),
                                        ("thismonth", tr(lang, Msg::AdvDateThisMonth)),
                                        ("lastmonth", tr(lang, Msg::AdvDateLastMonth)),
                                        ("thisyear", tr(lang, Msg::AdvDateThisYear)),
                                        ("lastyear", tr(lang, Msg::AdvDateLastYear)),
                                        ("custom", tr(lang, Msg::AdvDateCustom)),
                                    ];
                                    let cur = self.adv.date_mode.clone();
                                    if let Some(v) = theme::check_dropdown(
                                        ui,
                                        pal,
                                        "adv_date_mode",
                                        140.0,
                                        cur.as_str(),
                                        &date_opts,
                                    ) {
                                        if v != cur {
                                            self.adv.date_mode = v.to_string();
                                        }
                                    }
                                    if self.adv.date_mode == "custom" {
                                        ui.add(
                                            theme::text_input(&mut self.adv.date_from)
                                                .desired_width(112.0)
                                                .hint_text("YYYY-MM-DD"),
                                        );
                                        ui.label(RichText::new("~").color(pal.text_subtle));
                                        ui.add(
                                            theme::text_input(&mut self.adv.date_to)
                                                .desired_width(112.0)
                                                .hint_text("YYYY-MM-DD"),
                                        );
                                    }
                                });
                                ui.end_row();

                                ui.label(RichText::new(tr(lang, Msg::AdvEntryType)).size(12.5).color(label_color));
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for (kind, label) in [
                                            (EntryTypeFilter::All, tr(lang, Msg::AdvTypeAll)),
                                            (EntryTypeFilter::FilesOnly, tr(lang, Msg::AdvTypeFilesOnly)),
                                            (EntryTypeFilter::FoldersOnly, tr(lang, Msg::AdvTypeFoldersOnly)),
                                        ] {
                                            if theme::pill(ui, pal, label, self.adv.kind == kind)
                                                .clicked()
                                            {
                                                self.adv.kind = kind;
                                            }
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.checkbox(&mut self.adv.case_sensitive, tr(lang, Msg::AdvChkCase));
                                        ui.checkbox(&mut self.adv.fullpath, tr(lang, Msg::AdvChkFullPath));
                                        ui.checkbox(&mut self.adv.regex, tr(lang, Msg::AdvChkRegex));
                                    });
                                });
                                ui.end_row();
                            });

                    });

                ui.add_space(6.0);
                theme::settings_divider(ui, pal);
                ui.horizontal(|ui| {
                    if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::AdvReset))).clicked() {
                        do_reset = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::btn(
                            ui,
                            pal,
                            theme::Btn::new(tr(lang, Msg::AdvApplyClose)).primary(),
                        )
                        .clicked()
                        {
                            do_apply = true;
                        }
                    });
                });
            });

        if do_reset {
            self.adv = AdvSearchState::default();
        }
        if do_apply {
            let q = self.build_adv_query();
            self.search_query = q;
            self.sf_size.clear();
            self.sf_date.clear();
            self.filter_type = self.adv.kind;
            self.filter_case_sensitive = self.adv.case_sensitive;
            self.filter_match_path = self.adv.fullpath;
            self.use_regex = self.adv.regex;
            self.search_scope = SearchScope::Archive;
            self.rebuild_filter_and_sort();
            self.adv_search_open = false;
        }
        if do_close {
            self.adv_search_open = false;
        }
    }

    fn render_archive_toolbar(&mut self, ui: &mut Ui, pal: &theme::Palette, lang: Language) {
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
            if !dir.is_empty() {
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnUpLevel)).small()).clicked() {
                    let parent = dir
                        .rsplit_once('/')
                        .map(|(p, _)| p.to_string())
                        .unwrap_or_default();
                    self.navigate_to_dir(&parent);
                }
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

    fn render_empty_state(&mut self, ui: &mut Ui, pal: &theme::Palette, lang: Language) {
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
                        RichText::new(
                            tr(lang, Msg::WelcomeFormats)
                        )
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
    fn toolbar_right_width(&self, ui: &egui::Ui) -> f32 {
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
            + theme::btn_width(ui, &theme::Btn::new(tr(lang, Msg::BtnQueue)).badge(badge.as_deref()))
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
    fn render_toolbar_right(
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
            if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnQueue)).badge(badge.as_deref()))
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
            if let Some(new_enc) = theme::check_dropdown(
                ui,
                pal,
                "toolbar_encoding",
                132.0,
                self.encoding,
                &enc_opts,
            ) {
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

    fn render_risk_panel(&mut self, ctx: &Context, pal: &theme::Palette) {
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
                        RichText::new(tr(lang, Msg::RiskTitle).replace("{n}", &rep.flagged.len().to_string()))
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
                    ui.colored_label(pal.danger, tr(lang, Msg::RiskCritical).replace("{n}", &rep.critical_count.to_string()));
                    ui.colored_label(pal.warn, tr(lang, Msg::RiskWarning).replace("{n}", &rep.warning_count.to_string()));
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
                        theme::Btn::new(tr(self.config.language, Msg::BtnExtractWhitelist)).primary(),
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
                    if theme::btn(ui, pal, theme::Btn::new(tr(self.config.language, Msg::BtnExtractAll))).clicked() {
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

    fn render_repack_modal(&mut self, ctx: &Context, pal: &theme::Palette) {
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
                ui.label(RichText::new(tr(lang, Msg::RepackTargetFormat)).size(12.5).color(pal.text_muted));
                ui.horizontal(|ui| {
                    if theme::pill(ui, pal, tr(lang, Msg::RepackFormat7z), self.repack_format_7z).clicked() {
                        self.repack_format_7z = true;
                    }
                    if theme::pill(ui, pal, tr(lang, Msg::RepackFormatZip), !self.repack_format_7z).clicked() {
                        self.repack_format_7z = false;
                    }
                });
                ui.add_space(10.0);
                // dict-size slider (1..=128 MB, default 32)
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr(lang, Msg::LabelDictSize)).size(12.5).color(pal.text_muted));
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
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnRepackStart)).primary()).clicked() {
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
}

impl HyperZipApp {
    fn render_health_strip(&mut self, ui: &mut Ui) {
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
                ("…".to_string(), tr(lang, Msg::HealthScanning).to_string(), pal.text_muted)
            } else if let Some(err) = &error {
                ("!".to_string(), tr(lang, Msg::HealthError).replace("{err}", err), pal.danger)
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
                } else {
                    tr(lang, Msg::HealthAllPassed).to_string()
                };
                (rep.health_percent_text.clone(), status, color)
            } else {
                ("—".to_string(), tr(lang, Msg::HealthNotChecked).to_string(), pal.text_muted)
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
                        ui.label(
                            RichText::new(&pct)
                                .size(24.0)
                                .strong()
                                .color(status_color),
                        );
                        if scanning {
                            ui.spinner();
                        }
                    });
                    ui.label(RichText::new(&status).size(11.5).color(status_color));
                });
            };

            // Standard `.hz-health-actions`: a compact 2-column grid of
            // equal-width buttons (8px gaps), order 重新校验 / [抢救修复] /
            // 生成 PAR2 / 校验 PAR2 / 用 PAR2 修复. Rows use fixed-height
            // children so the grid never stretches across the card height.
            let act_items: Vec<(&'static str, &'static str, bool)> = {
                let mut v: Vec<(&'static str, &'static str, bool)> =
                    vec![(tr(lang, Msg::BtnRecheck), "scan", !busy)];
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
                let blake = report.as_ref().and_then(|r| r.blake3.as_deref());
                let (recovery_text, recovery_color) = if report.is_none() {
                    ("—".to_string(), pal.text_subtle)
                } else if has_recovery {
                    (tr(lang, Msg::Par2Generated).to_string(), pal.ok)
                } else {
                    (tr(lang, Msg::Par2NotGenerated).to_string(), pal.text_subtle)
                };

                let kv_row =
                    |ui: &mut Ui,
                     key: &str,
                     value: &str,
                     color: egui::Color32,
                     mono: bool,
                     copy: Option<&str>| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(key).size(11.5).color(pal.text_muted));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let mut text =
                                        RichText::new(value).size(11.5).color(color);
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
                                },
                            );
                        });
                    };

                kv_row(ui, &tr(lang, Msg::HealthCheckedEntries), &checked, pal.text, false, None);
                kv_row(
                    ui,
                    &tr(lang, Msg::HealthBlake3),
                    blake.unwrap_or("—"),
                    pal.text_subtle,
                    true,
                    blake,
                );
                kv_row(
                    ui,
                    &tr(lang, Msg::HealthRecoveryRecord),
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
                        tr(lang, Msg::HealthBadList).replace("{n}", &rep.corrupted_entries.len().to_string())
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
                                    ui.label(
                                        RichText::new(label).size(11.5).color(pal.text_muted),
                                    );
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

        match action {
            Some("scan") => self.start_health_scan(),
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
