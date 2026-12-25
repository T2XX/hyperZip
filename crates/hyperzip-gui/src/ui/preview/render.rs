use super::content::{preview_mono_size, PreviewContent, PreviewKind, PreviewMode};
use super::highlight::{highlight_code_to_layout_job, PREVIEW_HL_MAX_CHARS};
use super::markdown::render_markdown;
use super::text::{hex_dump_string, HEX_PREVIEW_BYTES};
use crate::app::HyperZipApp;
use crate::ui::i18n::{tr, Msg};
use crate::ui::theme::{self, Palette};
use egui::text::LayoutJob;
use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Frame, Label, Margin, RichText, ScrollArea,
    Sense, Stroke, TextFormat, TextWrapMode, Ui,
};

const PREVIEW_MD_MAX_CHARS: usize = 512_000;

fn render_preview_note(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.add(Label::new(RichText::new(text).size(11.5).color(pal.text_muted)).selectable(true));
}

fn mono_job(text: &str, size: f32, color: Color32, line_height: f32, wrap_width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: FontId::new(size, FontFamily::Monospace),
            color,
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    job
}

/// Shared Hex + ASCII body: note line, dump, optional footer note.
#[allow(clippy::too_many_arguments)]
fn render_hex_body(
    ui: &mut Ui,
    pal: &Palette,
    hex_dump: &str,
    note: &str,
    footer: Option<&str>,
    body_max_h: f32,
    inner_min_h: f32,
    id_salt: &'static str,
) {
    ScrollArea::both()
        .id_salt(id_salt)
        .max_height((body_max_h - 24.0).max(80.0))
        .min_scrolled_height(inner_min_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            render_preview_note(ui, pal, note);
            ui.add_space(6.0);
            let job = mono_job(hex_dump, 12.0, pal.text, 12.0 * 1.45, f32::INFINITY);
            ui.add(
                Label::new(job)
                    .wrap_mode(TextWrapMode::Extend)
                    .selectable(true),
            );
            if let Some(footer) = footer {
                ui.add_space(6.0);
                render_preview_note(ui, pal, footer);
            }
        });
}

/// Note text describing a Hex dump (truncated to `HEX_PREVIEW_BYTES`).
fn hex_note(lang: hyperzip_core::config::Language, byte_len: usize) -> String {
    if byte_len > HEX_PREVIEW_BYTES {
        tr(lang, Msg::PreviewHexTruncated).replace("{bytes}", "8 KiB")
    } else {
        tr(lang, Msg::PreviewHexLabel).to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_preview_body(
    ui: &mut Ui,
    preview: &PreviewContent,
    pal: &Palette,
    lang: hyperzip_core::config::Language,
    kind: PreviewKind,
    active_mode: PreviewMode,
    overflowed: bool,
    screen_h: f32,
    body_max_h: f32,
    inner_w: f32,
    inner_min_h: f32,
) {
    match preview {
        PreviewContent::Error(err) => {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(inner_w, inner_min_h), Sense::hover());
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
                egui::Layout::centered_and_justified(egui::Direction::TopDown),
            ));
            let text = tr(lang, Msg::PreviewFailed).replace("{err}", err);
            child.add(Label::new(RichText::new(text).size(13.0).color(pal.danger)).wrap());
        }
        PreviewContent::Image {
            texture,
            raw_prefix,
            truncated,
            ..
        } => {
            if active_mode == PreviewMode::Hex {
                render_hex_body(
                    ui,
                    pal,
                    &hex_dump_string(raw_prefix, HEX_PREVIEW_BYTES),
                    &hex_note(lang, raw_prefix.len()),
                    if *truncated {
                        Some(tr(lang, Msg::PreviewTruncatedNote))
                    } else {
                        None
                    },
                    body_max_h,
                    inner_min_h,
                    "hz_preview_image_hex_scroll",
                );
                return;
            }
            let tex_size = texture.size_vec2();
            let w = tex_size.x.max(1.0);
            let h = tex_size.y.max(1.0);
            let max_h = (screen_h * 0.55).min((body_max_h - 24.0).max(120.0));
            let scale = (inner_w / w).min(max_h / h).min(1.0);
            let disp = egui::vec2(w * scale, h * scale);
            let note = if *truncated {
                Some(tr(lang, Msg::PreviewTruncatedNote))
            } else {
                None
            };
            ScrollArea::both()
                .id_salt("hz_preview_image_scroll")
                .max_height((body_max_h - 24.0).max(80.0))
                .min_scrolled_height(inner_min_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(inner_w);
                    let total_h = inner_min_h.max(disp.y + if note.is_some() { 28.0 } else { 0.0 });
                    ui.allocate_ui_with_layout(
                        egui::vec2(inner_w, total_h),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            let content_h = disp.y + if note.is_some() { 22.0 } else { 0.0 };
                            let top_pad = ((total_h - content_h) * 0.5).max(0.0);
                            ui.add_space(top_pad);
                            ui.image((texture.id(), disp));
                            if let Some(n) = note {
                                ui.add_space(4.0);
                                render_preview_note(ui, pal, n);
                            }
                        },
                    );
                });
        }
        PreviewContent::BinaryHex {
            hex_dump,
            dump_bytes,
            text,
            truncated,
            ..
        } => {
            if active_mode == PreviewMode::Plain {
                if let Some(text) = text {
                    let mono_size = preview_mono_size(ui.ctx());
                    ScrollArea::vertical()
                        .id_salt("hz_preview_binary_text_scroll")
                        .max_height((body_max_h - 24.0).max(80.0))
                        .min_scrolled_height(inner_min_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            render_preview_note(ui, pal, tr(lang, Msg::PreviewLossyTextNote));
                            ui.add_space(6.0);
                            let job = mono_job(
                                text,
                                mono_size,
                                pal.text,
                                mono_size * 1.55,
                                f32::INFINITY,
                            );
                            ui.add(Label::new(job).wrap().selectable(true));
                            if *truncated {
                                ui.add_space(6.0);
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        });
                    return;
                }
            }
            render_hex_body(
                ui,
                pal,
                hex_dump,
                &hex_note(lang, *dump_bytes),
                None,
                body_max_h,
                inner_min_h,
                "hz_preview_hex_scroll",
            );
        }
        PreviewContent::Text {
            content,
            highlighted,
            truncated,
            ..
        } => {
            let mono_size = preview_mono_size(ui.ctx());
            let expanded = || content.replace('\t', "    ");
            if active_mode == PreviewMode::Hex {
                let bytes = content.as_bytes();
                render_hex_body(
                    ui,
                    pal,
                    &hex_dump_string(bytes, HEX_PREVIEW_BYTES),
                    &hex_note(lang, bytes.len()),
                    if *truncated {
                        Some(tr(lang, Msg::PreviewTruncatedNote))
                    } else {
                        None
                    },
                    body_max_h,
                    inner_min_h,
                    "hz_preview_text_hex_scroll",
                );
            } else if kind == PreviewKind::Markdown && active_mode == PreviewMode::Rendered {
                ScrollArea::vertical()
                    .id_salt("hz_preview_md_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_markdown(ui, pal, content);
                        if overflowed || *truncated {
                            ui.add_space(6.0);
                            if overflowed {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewOverflowNote));
                                ui.add_space(2.0);
                            }
                            if *truncated {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        }
                    });
            } else if kind == PreviewKind::Code && active_mode == PreviewMode::Highlight {
                ScrollArea::both()
                    .id_salt("hz_preview_code_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let job = highlighted.clone().unwrap_or_else(|| {
                            let lang_key = match preview {
                                PreviewContent::Text { lang, .. } => lang.as_str(),
                                _ => "plain",
                            };
                            highlight_code_to_layout_job(
                                &expanded(),
                                lang_key,
                                pal.dark,
                                pal.text,
                                mono_size,
                            )
                        });
                        ui.add(
                            Label::new(job)
                                .wrap_mode(TextWrapMode::Extend)
                                .selectable(true),
                        );
                        if overflowed || *truncated {
                            ui.add_space(6.0);
                            if overflowed {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewOverflowNote));
                                ui.add_space(2.0);
                            }
                            if *truncated {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        }
                    });
            } else {
                let display = expanded();
                ScrollArea::vertical()
                    .id_salt("hz_preview_plain_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let job = mono_job(
                            &display,
                            mono_size,
                            pal.text,
                            mono_size * 1.55,
                            f32::INFINITY,
                        );
                        ui.add(Label::new(job).wrap().selectable(true));
                        if overflowed || *truncated {
                            ui.add_space(6.0);
                            if overflowed {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewOverflowNote));
                                ui.add_space(2.0);
                            }
                            if *truncated {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        }
                    });
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewAction {
    Close,
    Prev,
    Next,
}

impl HyperZipApp {
    pub(crate) fn render_preview_modal(&mut self, ctx: &Context) {
        if !self.show_preview {
            return;
        }
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let title = self
            .preview_entry_idx
            .and_then(|i| self.entries.get(i))
            .map(|e| e.path.clone())
            .or_else(|| {
                self.preview_content
                    .as_ref()
                    .and_then(|c| c.filename().map(str::to_string))
            })
            .unwrap_or_else(|| tr(lang, Msg::PreviewTitle).to_string());

        let mut active_mode = PreviewMode::Plain;
        let mut kind = PreviewKind::None;
        let mut overflowed = false;
        let mut binary_has_text = false;
        match self.preview_content.as_ref() {
            Some(PreviewContent::Text {
                lang: text_lang,
                content,
                is_markdown,
                ..
            }) => {
                let is_md = *is_markdown;
                let is_code = !is_md && text_lang != "plain";
                let default_mode = if is_md {
                    PreviewMode::Rendered
                } else if is_code {
                    PreviewMode::Highlight
                } else {
                    PreviewMode::Plain
                };
                let mut mode = self.preview_mode.unwrap_or(default_mode);
                if is_md {
                    kind = PreviewKind::Markdown;
                    if !matches!(
                        mode,
                        PreviewMode::Rendered | PreviewMode::Source | PreviewMode::Hex
                    ) {
                        mode = PreviewMode::Rendered;
                    }
                } else if is_code {
                    kind = PreviewKind::Code;
                    if !matches!(
                        mode,
                        PreviewMode::Highlight | PreviewMode::Plain | PreviewMode::Hex
                    ) {
                        mode = PreviewMode::Highlight;
                    }
                } else {
                    kind = PreviewKind::Text;
                    if !matches!(mode, PreviewMode::Plain | PreviewMode::Hex) {
                        mode = PreviewMode::Plain;
                    }
                }
                let char_len = content.chars().count();
                if is_md && mode == PreviewMode::Rendered && char_len > PREVIEW_MD_MAX_CHARS {
                    mode = PreviewMode::Source;
                    overflowed = true;
                }
                if is_code && mode == PreviewMode::Highlight && char_len > PREVIEW_HL_MAX_CHARS {
                    mode = PreviewMode::Plain;
                    overflowed = true;
                }
                active_mode = mode;
            }
            Some(PreviewContent::Image { .. }) => {
                kind = PreviewKind::Image;
                let mut mode = self.preview_mode.unwrap_or(PreviewMode::Image);
                if !matches!(mode, PreviewMode::Image | PreviewMode::Hex) {
                    mode = PreviewMode::Image;
                }
                active_mode = mode;
            }
            Some(PreviewContent::BinaryHex { text, .. }) => {
                kind = PreviewKind::Binary;
                binary_has_text = text.is_some();
                let default_mode = if binary_has_text {
                    PreviewMode::Plain
                } else {
                    PreviewMode::Hex
                };
                let mut mode = self.preview_mode.unwrap_or(default_mode);
                if !matches!(mode, PreviewMode::Plain | PreviewMode::Hex) {
                    mode = PreviewMode::Plain;
                }
                if mode == PreviewMode::Plain && !binary_has_text {
                    mode = PreviewMode::Hex;
                }
                active_mode = mode;
            }
            _ => {}
        }
        if self.preview_content.is_some() {
            self.preview_mode = Some(active_mode);
        }

        let mode_options: Vec<(PreviewMode, &'static str)> = match kind {
            PreviewKind::Markdown => vec![
                (PreviewMode::Rendered, tr(lang, Msg::PreviewModeRendered)),
                (PreviewMode::Source, tr(lang, Msg::PreviewModeSource)),
                (PreviewMode::Hex, tr(lang, Msg::PreviewModeHex)),
            ],
            PreviewKind::Code => vec![
                (PreviewMode::Highlight, tr(lang, Msg::PreviewModeHighlight)),
                (PreviewMode::Plain, tr(lang, Msg::PreviewModePlain)),
                (PreviewMode::Hex, tr(lang, Msg::PreviewModeHex)),
            ],
            PreviewKind::Text => vec![
                (PreviewMode::Plain, tr(lang, Msg::PreviewModePlain)),
                (PreviewMode::Hex, tr(lang, Msg::PreviewModeHex)),
            ],
            PreviewKind::Image => vec![
                (PreviewMode::Image, tr(lang, Msg::PreviewModeImage)),
                (PreviewMode::Hex, tr(lang, Msg::PreviewModeHex)),
            ],
            PreviewKind::Binary => {
                if binary_has_text {
                    vec![
                        (PreviewMode::Plain, tr(lang, Msg::PreviewModeText)),
                        (PreviewMode::Hex, tr(lang, Msg::PreviewModeHex)),
                    ]
                } else {
                    vec![(PreviewMode::Hex, tr(lang, Msg::PreviewModeHex))]
                }
            }
            PreviewKind::None => Vec::new(),
        };

        let screen = ctx.screen_rect();
        let max_w = (screen.width() * 0.94).min(920.0);
        let content_w = (max_w - 48.0).max(240.0);
        let screen_h = screen.height();
        let body_max_h = (screen_h * 0.60).max(180.0);
        let inner_min_h = (260.0_f32 - 24.0)
            .min((body_max_h - 24.0).max(60.0))
            .max(60.0);

        let preview_ref = self.preview_content.as_ref();
        let loading = self.preview_loading;
        let mut action: Option<PreviewAction> = None;
        let mut selected_mode: Option<PreviewMode> = None;

        theme::modal_shell(ctx, "hz_preview_modal", &pal, content_w, |ui| {
            ui.set_width(content_w);

            // Header: path title + Prev / Next / Close
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnClose))).clicked() {
                        action = Some(PreviewAction::Close);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::PreviewNext))).clicked() {
                        action = Some(PreviewAction::Next);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::PreviewPrev))).clicked() {
                        action = Some(PreviewAction::Prev);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            Label::new(RichText::new(&title).heading().strong().color(pal.text))
                                .truncate(),
                        );
                    });
                });
            });

            // View-mode dropdown: natural format (text / image) vs. raw Hex (binary).
            if preview_ref.is_some() && mode_options.len() > 1 {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(Label::new(
                        RichText::new(tr(lang, Msg::PreviewViewLabel))
                            .size(11.5)
                            .color(pal.text_muted),
                    ));
                    if let Some(mode) = theme::check_dropdown(
                        ui,
                        &pal,
                        "hz_preview_mode_dropdown",
                        148.0,
                        active_mode,
                        &mode_options,
                    ) {
                        selected_mode = Some(mode);
                    }
                });
            }

            ui.add_space(16.0);

            // Body card
            let body_frame = Frame::NONE
                .fill(theme::with_alpha(pal.bg, 0.60))
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(pal.radius))
                .inner_margin(Margin::same(12));
            body_frame.show(ui, |ui| {
                ui.set_width(content_w - 24.0);
                let inner_w = ui.available_width().max(120.0);
                if let Some(preview) = preview_ref {
                    render_preview_body(
                        ui,
                        preview,
                        &pal,
                        lang,
                        kind,
                        active_mode,
                        overflowed,
                        screen_h,
                        body_max_h,
                        inner_w,
                        inner_min_h,
                    );
                } else {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(inner_w, inner_min_h), Sense::hover());
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(
                        egui::Layout::centered_and_justified(egui::Direction::TopDown),
                    ));
                    let text = if loading {
                        tr(lang, Msg::PreviewLoading)
                    } else {
                        tr(lang, Msg::PreviewTitle)
                    };
                    child.add(Label::new(RichText::new(text).size(13.0).color(pal.text)).wrap());
                }
            });

            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    Label::new(
                        RichText::new(tr(lang, Msg::PreviewHint))
                            .size(11.5)
                            .color(pal.text_muted),
                    )
                    .wrap(),
                );
            });
        });

        match action {
            Some(PreviewAction::Close) => self.close_preview(),
            Some(PreviewAction::Prev) => self.preview_adjacent_entry(ctx, -1),
            Some(PreviewAction::Next) => self.preview_adjacent_entry(ctx, 1),
            None => {
                if let Some(mode) = selected_mode {
                    self.preview_mode = Some(mode);
                }
            }
        }
    }
}
