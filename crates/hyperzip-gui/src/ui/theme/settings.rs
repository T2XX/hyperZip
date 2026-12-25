use super::icons::{paint_icon, Icon};
use super::palette::{with_alpha, Palette};
use egui::{
    Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Sense, Stroke,
    StrokeKind,
};

pub fn settings_section_header(ui: &mut egui::Ui, pal: &Palette, title: &str) {
    ui.add_space(8.0);
    ui.label(
        RichText::new(title)
            .size(12.5)
            .strong()
            .color(pal.text_muted),
    );
    ui.add_space(4.0);
}

pub fn settings_card<R>(
    ui: &mut egui::Ui,
    pal: &Palette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::NONE
        .fill(pal.surface)
        .stroke(Stroke::new(1.0_f32, with_alpha(pal.border, 0.7)))
        .corner_radius(CornerRadius::same(pal.radius_lg))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, add_contents)
}

pub fn settings_divider(ui: &mut egui::Ui, pal: &Palette) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, with_alpha(pal.border, 0.55));
    ui.add_space(4.0);
}

pub fn settings_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    icon: Icon,
    title: &str,
    subtitle: Option<&str>,
    right_widget: impl FnOnce(&mut egui::Ui),
) {
    let avail = ui.available_width();
    if avail < 420.0 {
        // Narrow: stack vertically — text block first, controls below.
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (irect, _) = ui.allocate_exact_size(egui::vec2(16.0, 22.0), Sense::hover());
                let icon_rect =
                    egui::Rect::from_center_size(irect.center(), egui::vec2(16.0, 16.0));
                paint_icon(ui.painter(), icon_rect, icon, pal.text_muted);
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(13.5).color(pal.text));
                    if let Some(sub) = subtitle {
                        ui.label(RichText::new(sub).size(11.5).color(pal.text_muted));
                    }
                });
            });
            ui.horizontal(|ui| {
                right_widget(ui);
            });
        });
    } else {
        ui.horizontal(|ui| {
            ui.set_min_height(44.0);
            ui.spacing_mut().item_spacing.x = 10.0;
            let (irect, _) = ui.allocate_exact_size(egui::vec2(16.0, 44.0), Sense::hover());
            let icon_rect = egui::Rect::from_center_size(irect.center(), egui::vec2(16.0, 16.0));
            paint_icon(ui.painter(), icon_rect, icon, pal.text_muted);
            let text_max = (avail * 0.58).max(160.0);
            ui.allocate_ui_with_layout(
                egui::vec2(text_max, 44.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(text_max);
                        ui.label(RichText::new(title).size(13.5).color(pal.text));
                        if let Some(sub) = subtitle {
                            ui.label(RichText::new(sub).size(11.5).color(pal.text_muted));
                        }
                    });
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                right_widget(ui);
            });
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModePreview {
    Light,
    Dark,
    System,
}

pub fn theme_mode_card(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    mode_preview: ModePreview,
    selected: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(96.0, 76.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let painter = ui.painter();
    let card_r = CornerRadius::same(pal.radius_lg.min(12));
    painter.rect_filled(rect, card_r, if hovered { pal.wash } else { pal.surface });
    if selected {
        painter.rect_stroke(
            rect,
            card_r,
            Stroke::new(2.0_f32, pal.accent),
            StrokeKind::Inside,
        );
    } else {
        painter.rect_stroke(
            rect,
            card_r,
            Stroke::new(1.0_f32, pal.border),
            StrokeKind::Inside,
        );
    }

    let thumb = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::vec2(80.0, 40.0));
    let draw_thumb = |p: &egui::Painter, r: egui::Rect, light: bool, accent: Color32| {
        let (bg_c, ink_c) = if light {
            (
                Color32::from_rgb(250, 250, 252),
                Color32::from_rgb(36, 40, 48),
            )
        } else {
            (
                Color32::from_rgb(24, 26, 32),
                Color32::from_rgb(222, 228, 238),
            )
        };
        p.rect_filled(r, CornerRadius::same(4), bg_c);
        let nav = egui::Rect::from_min_size(
            r.min + egui::vec2(4.0, 4.0),
            egui::vec2(9.0, r.height() - 8.0),
        );
        p.rect_filled(nav, CornerRadius::same(2), with_alpha(ink_c, 0.22));
        let lines = [
            (17.0, 8.0, 30.0, 0.75),
            (17.0, 14.5, 20.0, 0.45),
            (17.0, 27.0, 34.0, 0.45),
            (17.0, 33.0, 26.0, 0.35),
        ];
        for (x, y, w, a) in lines {
            let lr = egui::Rect::from_min_size(
                egui::pos2(r.left() + x, r.top() + y),
                egui::vec2(w, 2.2),
            );
            p.rect_filled(lr, 1.0, with_alpha(ink_c, a));
        }
        let accent_btn = egui::Rect::from_min_size(
            egui::pos2(r.right() - 23.0, r.top() + 8.0),
            egui::vec2(15.0, 8.0),
        );
        p.rect_filled(accent_btn, CornerRadius::same(2), accent);
    };
    match mode_preview {
        ModePreview::Light => draw_thumb(painter, thumb, true, pal.accent),
        ModePreview::Dark => draw_thumb(painter, thumb, false, pal.accent),
        ModePreview::System => {
            draw_thumb(painter, thumb, true, pal.accent);
            let right =
                egui::Rect::from_min_max(egui::pos2(thumb.center().x, thumb.min.y), thumb.max);
            let clipped = painter.with_clip_rect(right);
            draw_thumb(&clipped, thumb, false, pal.accent);
            painter.line_segment(
                [
                    egui::pos2(thumb.center().x, thumb.top() + 1.0),
                    egui::pos2(thumb.center().x, thumb.bottom() - 1.0),
                ],
                Stroke::new(1.0_f32, with_alpha(pal.border_strong, 0.75)),
            );
        }
    }
    painter.rect_stroke(
        thumb,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, with_alpha(pal.border, 0.85)),
        StrokeKind::Inside,
    );

    let label_color = if selected { pal.text } else { pal.text_muted };
    let galley = painter.layout_no_wrap(
        label.to_string(),
        FontId::new(11.5, FontFamily::Proportional),
        label_color,
    );
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.bottom() - 8.0 - galley.size().y,
        ),
        galley,
        label_color,
    );
    resp
}

pub fn accent_swatch(ui: &mut egui::Ui, color: Color32, selected: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let center = rect.center();
    let painter = ui.painter();
    if selected {
        let ring = if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::from_rgb(26, 26, 26)
        };
        painter.circle_stroke(center, 14.0, Stroke::new(2.0_f32, ring));
    }
    painter.circle_filled(center, 12.0, color);
    if resp.hovered() {
        painter.circle_stroke(
            center,
            12.0,
            Stroke::new(2.0_f32, with_alpha(Color32::WHITE, 0.35)),
        );
    }
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}
