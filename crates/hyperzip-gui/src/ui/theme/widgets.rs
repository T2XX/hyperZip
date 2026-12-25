use super::icons::{paint_icon, Icon};
use super::palette::{with_alpha, Palette};
use egui::{
    Color32, CornerRadius, FontFamily, FontId, Id, Margin, Response, Sense, Stroke, StrokeKind,
};

/// Small rounded state chip (`.hz-queue-state`): muted pill background with
/// a state-colored label.
pub fn state_chip(ui: &mut egui::Ui, pal: &Palette, label: &str, color: Color32) {
    let font = FontId::new(11.0, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let size = egui::vec2(galley.size().x + 12.0, 18.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(pal.radius_sm),
        if pal.dark {
            Color32::from_white_alpha(18)
        } else {
            Color32::from_black_alpha(16)
        },
    );
    ui.painter().galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
}

pub fn menu_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(pal.overlay)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(pal.radius))
        .inner_margin(Margin::same(6))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 16,
            spread: 0,
            color: if pal.dark {
                Color32::from_black_alpha(120)
            } else {
                Color32::from_black_alpha(44)
            },
        })
}

pub fn menu_item(ui: &mut egui::Ui, pal: &Palette, label: &str) -> Response {
    let w = ui.available_width().max(160.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, CornerRadius::same(pal.radius_sm), pal.wash);
    }
    let color = if hovered { pal.accent } else { pal.text };
    let g = painter.layout_no_wrap(
        label.to_string(),
        FontId::new(12.5, FontFamily::Proportional),
        color,
    );
    painter.galley(
        egui::pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0),
        g,
        color,
    );
    resp
}

pub fn risk_badge(ui: &mut egui::Ui, pal: &Palette, label: &str, danger: bool) -> Response {
    let color = if danger { pal.danger } else { pal.warn };
    let font = FontId::new(12.0, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let h = 30.0_f32;
    let w = 10.0 + 14.0 + 5.0 + galley.size().x + 10.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(pal.radius),
        with_alpha(color, if hovered { 0.22 } else { 0.14 }),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(pal.radius),
        Stroke::new(1.0_f32, with_alpha(color, if hovered { 0.8 } else { 0.5 })),
        StrokeKind::Inside,
    );
    let irect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 10.0 + 7.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    paint_icon(painter, irect, Icon::Warning, color);
    painter.galley(
        egui::pos2(
            rect.left() + 10.0 + 14.0 + 5.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    resp
}

/// Measured width of `risk_badge()`.
pub fn risk_badge_width(ui: &egui::Ui, label: &str) -> f32 {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(12.0, FontFamily::Proportional),
        Color32::PLACEHOLDER,
    );
    10.0 + 14.0 + 5.0 + galley.size().x + 10.0
}

/// Measured size of `.hz-pill`, shared by `pill()` and layouts that reserve room for pills.
pub fn pill_size(ui: &egui::Ui, label: &str) -> egui::Vec2 {
    let font = FontId::new(11.0, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let w = galley.size().x + 24.0;
    let h = 28.0_f32.max(galley.size().y + 10.0);
    egui::vec2(w, h)
}

/// Compact pill (`.hz-pill`) used by the status-bar core selector and adv-search presets.
pub fn pill(ui: &mut egui::Ui, pal: &Palette, label: &str, active: bool) -> Response {
    let size = pill_size(ui, label);
    let font = FontId::new(11.0, FontFamily::Proportional);
    let color = if active { pal.accent } else { pal.text_muted };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, CornerRadius::same(pal.radius), pal.accent_soft);
        painter.rect_stroke(
            rect,
            CornerRadius::same(pal.radius),
            Stroke::new(1.0_f32, pal.accent),
            StrokeKind::Inside,
        );
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(pal.radius), pal.wash);
    }
    let fg = if active {
        pal.accent
    } else if hovered {
        pal.text
    } else {
        pal.text_muted
    };
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        fg,
    );
    resp
}

/// Segmented scope control + shortcut hint chips, mirroring the Standard
/// popup's `.hz-seg` / `.hz-seg-hints`. Returns the index of a newly clicked button.
pub fn scope_segment(
    ui: &mut egui::Ui,
    pal: &Palette,
    active: usize,
    icons: [Icon; 3],
    labels: [&str; 3],
    hints: [&str; 3],
) -> Option<usize> {
    let painter = ui.painter().clone();
    let font = FontId::new(12.0, FontFamily::Proportional);
    let pad = 3.0_f32;
    let gap = 4.0_f32;
    let seg_h = 34.0_f32;
    let (seg_rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), seg_h), Sense::hover());
    painter.rect_filled(
        seg_rect,
        CornerRadius::same(pal.radius),
        if pal.dark {
            Color32::from_black_alpha(60)
        } else {
            Color32::from_black_alpha(13)
        },
    );
    painter.rect_stroke(
        seg_rect,
        CornerRadius::same(pal.radius),
        Stroke::new(1.0_f32, pal.border),
        StrokeKind::Inside,
    );
    let cell_w = (seg_rect.width() - pad * 2.0 - gap * 2.0) / 3.0;
    let mut clicked = None;
    for i in 0..3 {
        let x = seg_rect.left() + pad + i as f32 * (cell_w + gap);
        let cell = egui::Rect::from_min_size(
            egui::pos2(x, seg_rect.top() + pad),
            egui::vec2(cell_w, seg_h - pad * 2.0),
        );
        let resp = ui
            .interact(cell, Id::new(("hz_seg", i)).with(labels[i]), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let is_active = i == active;
        if is_active {
            painter.rect_filled(cell, CornerRadius::same(pal.radius_sm), pal.raised);
            painter.rect_stroke(
                cell,
                CornerRadius::same(pal.radius_sm),
                Stroke::new(1.0_f32, pal.border),
                StrokeKind::Inside,
            );
        } else if resp.hovered() {
            painter.rect_filled(cell, CornerRadius::same(pal.radius_sm), pal.wash);
        }
        let color = if is_active {
            pal.accent
        } else if resp.hovered() {
            pal.text
        } else {
            pal.text_muted
        };
        let galley = painter.layout_no_wrap(labels[i].to_string(), font.clone(), color);
        let icon_s = 14.0;
        let igap = 6.0;
        let total = icon_s + igap + galley.size().x;
        let cx = cell.center().x - total / 2.0;
        paint_icon(
            &painter,
            egui::Rect::from_min_size(
                egui::pos2(cx, cell.center().y - icon_s / 2.0),
                egui::vec2(icon_s, icon_s),
            ),
            icons[i],
            color,
        );
        painter.galley(
            egui::pos2(cx + icon_s + igap, cell.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    // Shortcut hint chips (`.hz-kbd`), one centered per column.
    ui.add_space(2.0);
    let hint_font = FontId::new(10.5, FontFamily::Monospace);
    let (hint_rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), Sense::hover());
    let col_w = hint_rect.width() / 3.0;
    for (i, hint) in hints.iter().enumerate() {
        let g = painter.layout_no_wrap((*hint).to_string(), hint_font.clone(), pal.text_muted);
        let chip = egui::Rect::from_center_size(
            egui::pos2(
                hint_rect.left() + col_w * (i as f32 + 0.5),
                hint_rect.center().y,
            ),
            egui::vec2(g.size().x + 18.0, 16.0),
        );
        painter.rect_filled(
            chip,
            CornerRadius::same(pal.radius_xs),
            if pal.dark {
                Color32::from_white_alpha(15)
            } else {
                Color32::from_black_alpha(12)
            },
        );
        painter.rect_stroke(
            chip,
            CornerRadius::same(pal.radius_xs),
            Stroke::new(1.0_f32, pal.border),
            StrokeKind::Inside,
        );
        painter.galley(
            egui::pos2(
                chip.center().x - g.size().x / 2.0,
                chip.center().y - g.size().y / 2.0,
            ),
            g,
            pal.text_muted,
        );
    }
    clicked
}
