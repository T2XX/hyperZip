use super::icons::{paint_icon, Icon};
use super::palette::{with_alpha, Palette};
use super::widgets::menu_frame;
use egui::{CornerRadius, FontFamily, FontId, Id, Margin, Response, Sense, Stroke, StrokeKind};

pub fn check_dropdown<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    pal: &Palette,
    id: impl std::hash::Hash,
    width: f32,
    selected: T,
    options: &[(T, &str)],
) -> Option<T> {
    let ctx = ui.ctx().clone();
    let base_id = ui.make_persistent_id(id);
    let open_id = base_id.with("open");
    let mut open = ui.memory(|m| m.data.get_temp::<bool>(open_id).unwrap_or(false));
    let label = options
        .iter()
        .find(|(v, _)| *v == selected)
        .map(|(_, l)| *l)
        .unwrap_or("");
    let font = FontId::new(12.5, FontFamily::Proportional);
    let height = 32.0_f32;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let painter = ui.painter();
    let radius = CornerRadius::same(pal.radius);
    painter.rect_filled(
        rect,
        radius,
        if hovered || open {
            pal.wash
        } else {
            pal.surface
        },
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0_f32,
            if open || hovered {
                pal.border_strong
            } else {
                pal.border
            },
        ),
        StrokeKind::Inside,
    );
    let trigger_text_w = (width - 12.0 - 26.0).max(0.0);
    let mut label_job = egui::text::LayoutJob::single_section(
        label.to_string(),
        egui::TextFormat {
            font_id: font.clone(),
            color: pal.text,
            ..Default::default()
        },
    );
    label_job.wrap = egui::text::TextWrapping {
        max_width: trigger_text_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = painter.layout_job(label_job);
    painter.galley(
        egui::pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0),
        g,
        pal.text,
    );
    let caret = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 14.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    paint_icon(painter, caret, Icon::ChevronDown, pal.text_muted);

    let trigger_clicked = resp.clicked();
    if trigger_clicked {
        open = !open;
    }
    let opened_now = trigger_clicked && open;
    let mut picked: Option<T> = None;

    if open {
        let menu_h = options.len() as f32 * 30.0 + 12.0 + 4.0;
        let screen = ctx.screen_rect();
        let item_text_x = 28.0;
        let item_pad_right = 12.0;
        let widest = options
            .iter()
            .map(|(_, text)| {
                ui.painter()
                    .layout_no_wrap((*text).to_string(), font.clone(), pal.text)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max);
        let inner_w = (width - 12.0)
            .max(widest + item_text_x + item_pad_right)
            .min((screen.width() - 48.0).max(60.0));
        let menu_w = inner_w + 12.0;
        let menu_x = rect
            .left()
            .min(screen.right() - menu_w - 8.0)
            .max(screen.left() + 8.0);
        let below = rect.left_bottom() + egui::vec2(0.0, 4.0);
        let drop_y = if below.y + menu_h > screen.bottom() && rect.top() - menu_h >= screen.top() {
            rect.top() - menu_h - 4.0
        } else {
            below.y
        };
        let menu_pos = egui::pos2(menu_x, drop_y);
        let area_id = base_id.with("menu");
        let area_resp = egui::Area::new(area_id)
            .order(egui::Order::Foreground)
            .fixed_pos(menu_pos)
            .show(&ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                menu_frame(pal).show(ui, |ui| {
                    ui.set_min_width(inner_w);
                    for (val, text) in options {
                        let (irect, iresp) =
                            ui.allocate_exact_size(egui::vec2(inner_w, 30.0), Sense::click());
                        let iresp = iresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let selected_item = *val == selected;
                        let ipainter = ui.painter();
                        if iresp.hovered() {
                            ipainter.rect_filled(
                                irect,
                                CornerRadius::same(pal.radius_sm),
                                pal.wash,
                            );
                        }
                        if selected_item {
                            let check_rect = egui::Rect::from_center_size(
                                egui::pos2(irect.left() + 15.0, irect.center().y),
                                egui::vec2(14.0, 14.0),
                            );
                            paint_icon(ipainter, check_rect, Icon::Check, pal.accent);
                        }
                        let ig =
                            ipainter.layout_no_wrap((*text).to_string(), font.clone(), pal.text);
                        ipainter.galley(
                            egui::pos2(
                                irect.left() + item_text_x,
                                irect.center().y - ig.size().y / 2.0,
                            ),
                            ig,
                            pal.text,
                        );
                        if iresp.clicked() {
                            picked = Some(*val);
                        }
                    }
                });
            });
        let clicked_outside = !opened_now
            && picked.is_none()
            && ctx.input(|i| i.pointer.any_click())
            && ctx
                .input(|i| i.pointer.latest_pos())
                .map(|pos| !area_resp.response.rect.contains(pos) && !rect.contains(pos))
                .unwrap_or(false);
        let escaped = !opened_now && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if picked.is_some() || clicked_outside || escaped {
            open = false;
        }
    }
    ui.memory_mut(|m| m.data.insert_temp(open_id, open));
    picked
}

/// Compact Fluent-style slider: 4 px track, 14 px solid round thumb, and a
/// right-aligned monospace value label (e.g. `78%`, `12 px`).
#[allow(clippy::too_many_arguments)]
pub fn fluent_slider(
    ui: &mut egui::Ui,
    pal: &Palette,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    track_width: f32,
    suffix: &str,
    decimals: usize,
) -> Response {
    let min = *range.start();
    let max = *range.end();
    let step = if step <= 0.0 { 1.0 } else { step };
    let track_w = track_width.clamp(160.0, 420.0);
    let label_w = 48.0;
    let gap = 8.0;
    let h = 24.0;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(track_w + gap + label_w, h),
        Sense::click_and_drag(),
    );
    let mut resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let active = resp.hovered() || resp.dragged();
    let mut changed = false;
    if resp.clicked() || resp.dragged() {
        if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
            let track = egui::Rect::from_min_max(
                rect.min,
                egui::pos2(rect.left() + track_w, rect.bottom()),
            )
            .expand2(egui::vec2(8.0, 4.0));
            let clicked_on_track = resp.clicked() && track.contains(pos);
            if resp.dragged() || clicked_on_track {
                let t = ((pos.x - rect.left()) / track_w).clamp(0.0, 1.0);
                let raw = min + t * (max - min);
                let snapped = ((raw - min) / step).round() * step + min;
                let next = snapped.clamp(min, max);
                if (next - *value).abs() > 1e-5 {
                    *value = next;
                    changed = true;
                }
            }
        }
    }
    let current = (*value).clamp(min, max);
    let ratio = if (max - min).abs() < f32::EPSILON {
        0.0
    } else {
        ((current - min) / (max - min)).clamp(0.0, 1.0)
    };
    let painter = ui.painter();
    let cy = rect.center().y;
    let track_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), cy - 2.0),
        egui::pos2(rect.left() + track_w, cy + 2.0),
    );
    painter.rect_filled(track_rect, 2.0, pal.border_strong);
    if ratio > 0.0 {
        let fill_rect = egui::Rect::from_min_max(
            track_rect.min,
            egui::pos2(track_rect.left() + track_w * ratio, track_rect.max.y),
        );
        painter.rect_filled(fill_rect, 2.0, pal.accent);
    }
    let thumb_c = egui::pos2(track_rect.left() + track_w * ratio, cy);
    let radius = if active { 8.0 } else { 7.0 };
    if active {
        painter.circle_filled(thumb_c, radius + 4.0, with_alpha(pal.accent, 0.18));
    }
    painter.circle_filled(thumb_c, radius, pal.accent);
    painter.circle_stroke(
        thumb_c,
        radius,
        Stroke::new(1.0_f32, with_alpha(pal.surface, 0.9)),
    );
    let text = format!("{current:.decimals$}{suffix}");
    let galley = painter.layout_no_wrap(
        text,
        FontId::new(11.5, FontFamily::Monospace),
        pal.text_muted,
    );
    painter.galley(
        egui::pos2(
            rect.right() - galley.size().x.max(0.0),
            cy - galley.size().y / 2.0,
        ),
        galley,
        pal.text_muted,
    );
    if changed {
        resp.mark_changed();
    }
    resp
}

/// Single-line text input matching the height of adjacent buttons.
pub fn text_input<'a>(text: &'a mut String) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).margin(Margin::symmetric(10, 6))
}

/// Compact filter dropdown pill mirroring the Standard popup's `.hz-filter-trigger`:
/// auto-sized label + caret, accent-tinted when a non-default value is active.
/// The trigger shows `base_label` at the default value, otherwise the selected
/// option's text. Returns the value of a newly picked option.
pub fn filter_dropdown<'a>(
    ui: &mut egui::Ui,
    pal: &Palette,
    id: &'static str,
    base_label: &str,
    options: &[(&'a str, &'a str)],
    default_value: &str,
    current: &str,
) -> Option<&'a str> {
    let ctx = ui.ctx().clone();
    let base_id = Id::new(id);
    let open_id = base_id.with("open");
    let mut open = ctx.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let has_value = current != default_value;
    let label = if has_value {
        options
            .iter()
            .find(|(v, _)| *v == current)
            .map(|(_, l)| *l)
            .unwrap_or(base_label)
    } else {
        base_label
    };
    let font = FontId::new(12.0, FontFamily::Proportional);
    let painter = ui.painter().clone();
    let galley = painter.layout_no_wrap(label.to_string(), font.clone(), pal.text);
    let caret_w = 11.0_f32;
    let size = egui::vec2(galley.size().x + 22.0 + 6.0 + caret_w, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let radius = CornerRadius::same(pal.radius);
    let bg = if has_value {
        pal.accent_soft
    } else if resp.hovered() || open {
        pal.wash_strong
    } else {
        pal.btn_bg
    };
    let fg = if has_value { pal.accent } else { pal.text };
    painter.rect_filled(rect, radius, bg);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0_f32,
            if has_value || open {
                pal.accent
            } else if resp.hovered() {
                pal.border_strong
            } else {
                pal.border
            },
        ),
        StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(rect.left() + 11.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    paint_icon(
        &painter,
        egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - caret_w - 8.0,
                rect.center().y - caret_w / 2.0,
            ),
            egui::vec2(caret_w, caret_w),
        ),
        Icon::ChevronDown,
        if has_value {
            pal.accent
        } else {
            pal.text_muted
        },
    );
    if resp.clicked() {
        open = !open;
    }
    let opened_now = resp.clicked() && open;
    let mut picked: Option<&'a str> = None;
    if open {
        let item_h = 26.0_f32;
        let menu_h = options.len() as f32 * (item_h + 2.0) + 12.0 + 6.0;
        let screen = ctx.screen_rect();
        let widest = options
            .iter()
            .map(|(_, text)| {
                painter
                    .layout_no_wrap((*text).to_string(), font.clone(), pal.text)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max);
        let inner_w = (widest + 20.0 + 24.0)
            .max(152.0 - 12.0)
            .min(screen.width() - 60.0);
        let menu_w = inner_w + 12.0;
        let menu_x = rect
            .left()
            .min(screen.right() - menu_w - 8.0)
            .max(screen.left() + 8.0);
        let below = rect.left_bottom() + egui::vec2(0.0, 6.0);
        let drop_y = if below.y + menu_h > screen.bottom() && rect.top() - menu_h >= screen.top() {
            rect.top() - menu_h - 6.0
        } else {
            below.y
        };
        let area_resp = egui::Area::new(base_id.with("menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(menu_x, drop_y))
            .show(&ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                menu_frame(pal).show(ui, |ui| {
                    ui.set_min_width(inner_w);
                    for (val, text) in options {
                        let (irect, iresp) =
                            ui.allocate_exact_size(egui::vec2(inner_w, item_h), Sense::click());
                        let iresp = iresp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let is_sel = *val == current;
                        if is_sel || iresp.hovered() {
                            ui.painter().rect_filled(
                                irect,
                                CornerRadius::same(pal.radius_sm),
                                if is_sel { pal.accent_soft } else { pal.wash },
                            );
                        }
                        let color = if is_sel { pal.accent } else { pal.text };
                        let ig =
                            ui.painter()
                                .layout_no_wrap((*text).to_string(), font.clone(), color);
                        ui.painter().galley(
                            egui::pos2(irect.left() + 10.0, irect.center().y - ig.size().y / 2.0),
                            ig,
                            color,
                        );
                        if is_sel {
                            // Trailing ✓, like `.hz-filter-option.active::after`.
                            let cg = ui.painter().layout_no_wrap(
                                "✓".to_string(),
                                FontId::new(11.0, FontFamily::Proportional),
                                pal.accent,
                            );
                            ui.painter().galley(
                                egui::pos2(
                                    irect.right() - cg.size().x - 10.0,
                                    irect.center().y - cg.size().y / 2.0,
                                ),
                                cg,
                                pal.accent,
                            );
                        }
                        if iresp.clicked() {
                            picked = Some(*val);
                        }
                    }
                });
            });
        let clicked_outside = !opened_now
            && picked.is_none()
            && ctx.input(|i| i.pointer.any_click())
            && ctx
                .input(|i| i.pointer.latest_pos())
                .map(|pos| !area_resp.response.rect.contains(pos) && !rect.contains(pos))
                .unwrap_or(false);
        let escaped = !opened_now && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if picked.is_some() || clicked_outside || escaped {
            open = false;
        }
    }
    ctx.data_mut(|d| d.insert_temp(open_id, open));
    picked
}
