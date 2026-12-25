use super::palette::with_alpha;
use egui::{Color32, Sense, Stroke, StrokeKind};

// ===========================================================================
// Line icons (14px viewBox, stroke based)
// ===========================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Search,
    Gear,
    Warning,
    ChevronDown,
    ScopeArchive,
    ScopeSubfolders,
    ArchiveBox,
    Folder,
    File,
    ThemeContrast,
    Droplet,
    Palette,
    WindowBackdrop,
    Globe,
    Sliders,
    Check,
}

pub fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height()) / 14.0;
    let o = rect.min;
    let p = |x: f32, y: f32| o + egui::vec2(x * s, y * s);
    let stroke = Stroke::new((1.35 * s).max(1.0), color);
    let line = |a: (f32, f32), b: (f32, f32), st: Stroke| {
        painter.line_segment([p(a.0, a.1), p(b.0, b.1)], st);
    };
    match icon {
        Icon::Search => {
            painter.circle_stroke(p(6.0, 6.0), 4.2 * s, stroke);
            line((9.2, 9.2), (12.5, 12.5), stroke);
        }
        Icon::Gear => {
            painter.circle_stroke(p(7.0, 7.0), 3.6 * s, stroke);
            painter.circle_stroke(p(7.0, 7.0), 1.2 * s, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = a.sin_cos();
                line(
                    (7.0 + cs * 4.2, 7.0 + sn * 4.2),
                    (7.0 + cs * 5.8, 7.0 + sn * 5.8),
                    stroke,
                );
            }
        }
        Icon::Warning => {
            let pts = vec![p(7.0, 1.8), p(13.0, 12.2), p(1.0, 12.2), p(7.0, 1.8)];
            painter.add(egui::Shape::line(pts, stroke));
            line((7.0, 5.4), (7.0, 8.8), stroke);
            painter.circle_filled(p(7.0, 10.6), 0.8 * s, color);
        }
        Icon::ChevronDown => {
            line((3.0, 5.2), (7.0, 9.2), stroke);
            line((7.0, 9.2), (11.0, 5.2), stroke);
        }
        Icon::ScopeArchive => {
            line((2.0, 4.2), (12.0, 4.2), stroke);
            line((2.0, 7.0), (9.5, 7.0), stroke);
            line((2.0, 9.8), (7.0, 9.8), stroke);
        }
        Icon::Folder => {
            paint_folder_glyph(painter, rect, color);
        }
        Icon::File => {
            paint_file_glyph(painter, rect, color, false);
        }
        Icon::ThemeContrast => {
            painter.circle_stroke(p(7.0, 7.0), 5.2 * s, stroke);
            let mut pts = Vec::with_capacity(14);
            for i in 0..=12 {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.0;
                pts.push(p(7.0 + a.cos() * 5.2, 7.0 + a.sin() * 5.2));
            }
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Droplet => {
            painter.circle_stroke(p(7.0, 8.8), 3.7 * s, stroke);
            line((7.0, 1.8), (4.17, 6.42), stroke);
            line((7.0, 1.8), (9.83, 6.42), stroke);
        }
        Icon::Palette => {
            painter.circle_stroke(p(7.0, 7.0), 5.2 * s, stroke);
            painter.circle_filled(p(4.9, 6.0), 1.0 * s, color);
            painter.circle_filled(p(7.0, 4.4), 1.0 * s, color);
            painter.circle_filled(p(9.1, 6.0), 1.0 * s, color);
            painter.circle_stroke(p(8.8, 9.5), 1.2 * s, stroke);
        }
        Icon::WindowBackdrop => {
            painter.rect_stroke(
                egui::Rect::from_min_max(p(1.8, 2.6), p(12.2, 11.4)),
                1.8 * s,
                stroke,
                StrokeKind::Inside,
            );
            line((1.8, 5.3), (12.2, 5.3), stroke);
            painter.circle_filled(p(4.0, 3.95), 0.65 * s, color);
        }
        Icon::Globe => {
            painter.circle_stroke(p(7.0, 7.0), 5.2 * s, stroke);
            let meridian = egui::Shape::closed_line(
                (0..=16)
                    .map(|i| {
                        let a = i as f32 / 16.0 * std::f32::consts::TAU;
                        p(7.0 + a.sin() * 2.4, 7.0 - a.cos() * 5.2)
                    })
                    .collect(),
                stroke,
            );
            painter.add(meridian);
            line((1.8, 7.0), (12.2, 7.0), stroke);
            line((2.6, 4.3), (11.4, 4.3), stroke);
            line((2.6, 9.7), (11.4, 9.7), stroke);
        }
        Icon::Sliders => {
            line((2.0, 3.6), (12.0, 3.6), stroke);
            line((2.0, 7.0), (12.0, 7.0), stroke);
            line((2.0, 10.4), (12.0, 10.4), stroke);
            painter.circle_filled(p(4.8, 3.6), 1.35 * s, color);
            painter.circle_filled(p(9.2, 7.0), 1.35 * s, color);
            painter.circle_filled(p(5.8, 10.4), 1.35 * s, color);
        }
        Icon::Check => {
            line((2.8, 7.4), (5.8, 10.4), stroke);
            line((5.8, 10.4), (11.2, 3.8), stroke);
        }
        Icon::ScopeSubfolders => {
            // Tree glyph mirroring the Standard popup's `.hz-seg-icon`.
            line((3.0, 3.0), (3.0, 11.2), stroke);
            line((3.0, 7.0), (6.2, 7.0), stroke);
            line((3.0, 11.2), (6.2, 11.2), stroke);
            painter.rect_stroke(
                egui::Rect::from_min_max(p(6.2, 5.0), p(13.4, 8.4)),
                1.0 * s,
                stroke,
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                egui::Rect::from_min_max(p(6.2, 9.8), p(13.4, 13.0)),
                1.0 * s,
                stroke,
                StrokeKind::Inside,
            );
        }
        Icon::ArchiveBox => {
            // Archive box glyph mirroring the Standard popup's `.hz-seg-icon`.
            painter.rect_stroke(
                egui::Rect::from_min_max(p(2.2, 3.0), p(13.8, 13.0)),
                1.6 * s,
                stroke,
                StrokeKind::Inside,
            );
            line((2.2, 6.2), (13.8, 6.2), stroke);
            line((6.4, 9.0), (9.6, 9.0), stroke);
        }
    }
}

pub fn icon_label(ui: &mut egui::Ui, icon: Icon, color: Color32, size: f32) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
    rect
}

// ===========================================================================
// Entry glyphs
// ===========================================================================

/// Small painted icon geometry shared by the entry table and dialogs.
pub fn paint_file_glyph(painter: &egui::Painter, rect: egui::Rect, color: Color32, filled: bool) {
    let s = rect.width().min(rect.height()) / 16.0;
    let body = egui::Rect::from_min_size(
        rect.min + egui::vec2(3.0 * s, 1.5 * s),
        egui::vec2(10.0 * s, 13.0 * s),
    );
    if filled {
        painter.rect_filled(body, 2.0 * s, with_alpha(color, 0.16));
    }
    painter.rect_stroke(
        body,
        2.0 * s,
        Stroke::new(1.2 * s, color),
        StrokeKind::Inside,
    );
    let line = with_alpha(color, 0.6);
    for i in 0..2 {
        painter.hline(
            body.x_range().shrink(2.5 * s),
            body.top() + 5.4 * s + i as f32 * 3.2 * s,
            Stroke::new(1.0 * s, line),
        );
    }
}

pub fn paint_folder_glyph(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let s = rect.width().min(rect.height()) / 16.0;
    let tab = egui::Rect::from_min_size(
        rect.min + egui::vec2(2.0 * s, 2.5 * s),
        egui::vec2(6.0 * s, 3.0 * s),
    );
    painter.rect_filled(tab, 1.0 * s, with_alpha(color, 0.55));
    let body = egui::Rect::from_min_size(
        rect.min + egui::vec2(2.0 * s, 4.5 * s),
        egui::vec2(12.0 * s, 9.5 * s),
    );
    painter.rect_filled(body, 1.5 * s, with_alpha(color, 0.16));
    painter.rect_stroke(
        body,
        1.5 * s,
        Stroke::new(1.2 * s, color),
        StrokeKind::Inside,
    );
}
