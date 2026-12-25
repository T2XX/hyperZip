use super::icons::{paint_icon, Icon};
use super::palette::{with_alpha, Palette};
use egui::{Color32, CornerRadius, FontFamily, FontId, Response, Sense, Stroke, StrokeKind};

/// Measured width of `btn()` without allocating it — used to reserve space
/// so right-aligned toolbar groups can never overlap the left actions.
pub fn btn_width(ui: &egui::Ui, opts: &Btn<'_>) -> f32 {
    let font = FontId::new(12.0, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(opts.label.to_string(), font, Color32::PLACEHOLDER);
    let badge_w = opts
        .badge
        .filter(|b| !b.is_empty())
        .map(|b| {
            let g = ui.painter().layout_no_wrap(
                b.to_string(),
                FontId::new(11.0, FontFamily::Proportional),
                Color32::PLACEHOLDER,
            );
            4.0 + (g.size().x + 10.0).max(18.0)
        })
        .unwrap_or(0.0);
    let icon_w = if opts.icon.is_some() { 14.0 + 6.0 } else { 0.0 };
    let pad_x = if opts.small { 12.0 } else { 14.0 };
    let natural = icon_w + galley.size().x + badge_w + pad_x * 2.0;
    opts.width
        .unwrap_or(natural.max(opts.min_width.unwrap_or(0.0)))
}

#[derive(Clone, Copy, Default)]
pub struct Btn<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
    /// Trailing round badge (queue count).
    pub badge: Option<&'a str>,
    pub primary: bool,
    pub small: bool,
    pub enabled: bool,
    pub active: bool,
    pub min_width: Option<f32>,
    /// Exact button width; the label is elided with `…` when it overflows.
    pub width: Option<f32>,
    /// Left-align label (recent list rows / menu items).
    pub align_left: bool,
}

impl<'a> Btn<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            enabled: true,
            ..Default::default()
        }
    }
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn badge(mut self, badge: Option<&'a str>) -> Self {
        self.badge = badge;
        self
    }
    pub fn enabled(mut self, yes: bool) -> Self {
        self.enabled = yes;
        self
    }
    pub fn active(mut self, yes: bool) -> Self {
        self.active = yes;
        self
    }
    pub fn left(mut self) -> Self {
        self.align_left = true;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = Some(w);
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }
}

pub fn btn(ui: &mut egui::Ui, pal: &Palette, opts: Btn<'_>) -> Response {
    let font_size = 12.0;
    let text_color = if opts.primary {
        pal.on_accent
    } else {
        pal.text
    };
    let (pad_x, pad_y, min_h): (f32, f32, f32) = if opts.small {
        (12.0, 4.0, 26.0)
    } else {
        (14.0, 6.0, 32.0)
    };
    let icon_size = 14.0;
    let gap = 6.0;

    let font = FontId::new(font_size, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(opts.label.to_string(), font.clone(), text_color);
    let badge_galley = opts.badge.filter(|b| !b.is_empty()).map(|b| {
        ui.painter().layout_no_wrap(
            b.to_string(),
            FontId::new(11.0, FontFamily::Proportional),
            pal.on_accent,
        )
    });
    let badge_w = badge_galley
        .as_ref()
        .map(|g| 4.0 + (g.size().x + 10.0).max(18.0))
        .unwrap_or(0.0);
    let icon_w = if opts.icon.is_some() {
        icon_size + gap
    } else {
        0.0
    };
    let mut galley = galley;
    let mut content_w = icon_w + galley.size().x + badge_w;
    let w = opts
        .width
        .unwrap_or_else(|| (content_w + pad_x * 2.0).max(opts.min_width.unwrap_or(0.0)));
    if let Some(max_w) = opts.width {
        let avail = max_w - pad_x * 2.0 - icon_w - badge_w;
        if avail > 0.0 && galley.size().x > avail {
            let mut job = egui::text::LayoutJob::simple(
                opts.label.to_string(),
                font.clone(),
                text_color,
                avail,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(avail);
            galley = ui.painter().layout_job(job);
            content_w = icon_w + galley.size().x + badge_w;
        }
    }
    let h = min_h;

    let sense = if opts.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), sense);
    let hovered = opts.enabled && resp.hovered();
    let pressed = opts.enabled && resp.is_pointer_button_down_on();
    let radius = CornerRadius::same(pal.radius);
    let _ = pad_y;

    let (fill, stroke_color, fg) = if opts.primary {
        let fill = if pressed {
            pal.accent_active
        } else if hovered {
            pal.accent_hover
        } else {
            pal.accent
        };
        (
            fill,
            Color32::TRANSPARENT,
            if opts.enabled {
                pal.on_accent
            } else {
                with_alpha(pal.on_accent, 0.45)
            },
        )
    } else if opts.active {
        (
            pal.accent_soft,
            pal.accent,
            if opts.enabled {
                pal.accent
            } else {
                pal.text_subtle
            },
        )
    } else {
        let fill = if !opts.enabled {
            pal.btn_bg
        } else if pressed {
            pal.wash_strong
        } else if hovered {
            pal.wash
        } else {
            pal.btn_bg
        };
        let stroke_color = if hovered {
            pal.border_strong
        } else if !opts.enabled && pal.border.a() < 20 {
            with_alpha(pal.text, 0.08)
        } else {
            pal.border
        };
        let fg = if opts.enabled {
            pal.text
        } else {
            pal.text_subtle
        };
        (fill, stroke_color, fg)
    };

    let painter = ui.painter().clone();
    let faded = |c: Color32| {
        if opts.enabled {
            c
        } else {
            with_alpha(c, c.a() as f32 / 255.0 * 0.45)
        }
    };
    painter.rect_filled(rect, radius, if opts.primary { faded(fill) } else { fill });
    if stroke_color != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(
                1.0_f32,
                if opts.primary {
                    faded(stroke_color)
                } else {
                    stroke_color
                },
            ),
            StrokeKind::Inside,
        );
    }

    let mut x = if opts.align_left {
        rect.left() + pad_x
    } else {
        rect.center().x - content_w / 2.0
    };
    let cy = rect.center().y;
    if let Some(icon) = opts.icon {
        let irect = egui::Rect::from_center_size(
            egui::pos2(x + icon_size / 2.0, cy),
            egui::vec2(icon_size, icon_size),
        );
        paint_icon(&painter, irect, icon, fg);
        x += icon_size + gap;
    }
    let text_pos = egui::pos2(x, cy - galley.size().y / 2.0);
    painter.galley(text_pos, galley.clone(), fg);
    x += galley.size().x;
    if let Some(bg) = badge_galley {
        let bw = (bg.size().x + 10.0).max(18.0);
        let brect = egui::Rect::from_min_size(egui::pos2(x + 4.0, cy - 9.0), egui::vec2(bw, 18.0));
        painter.rect_filled(
            brect,
            9.0,
            if opts.primary {
                faded(pal.accent)
            } else {
                pal.accent
            },
        );
        painter.galley(
            egui::pos2(
                brect.center().x - bg.size().x / 2.0,
                brect.center().y - bg.size().y / 2.0,
            ),
            bg,
            if opts.enabled {
                pal.on_accent
            } else {
                with_alpha(pal.on_accent, 0.45)
            },
        );
    }
    resp
}

/// Transparent text/icon trigger (`.hz-search-opts-btn`).
#[allow(clippy::too_many_arguments)]
pub fn opts_button(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: Option<&str>,
    icon: Option<Icon>,
    active: bool,
    enabled: bool,
    height: f32,
    font_size: f32,
    pad_x: f32,
) -> Response {
    let font = FontId::new(font_size, FontFamily::Proportional);
    let galley = label.map(|l| {
        ui.painter()
            .layout_no_wrap(l.to_string(), font.clone(), pal.text_muted)
    });
    let gap = 5.0;
    let icon_w = if icon.is_some() { 14.0 } else { 0.0 };
    let label_w = galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let content_w = icon_w
        + if icon.is_some() && galley.is_some() {
            gap
        } else {
            0.0
        }
        + label_w;
    let w = content_w + pad_x * 2.0;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, height), sense);
    let hovered = enabled && resp.hovered();
    let mut fg = if active || hovered {
        pal.accent
    } else {
        pal.text_muted
    };
    if !enabled {
        fg = with_alpha(fg, 0.45);
    }
    let painter = ui.painter();
    if active || hovered {
        painter.rect_filled(rect, CornerRadius::same(pal.radius_sm), pal.wash_strong);
    }
    let mut x = rect.center().x - content_w / 2.0;
    if let Some(icon) = icon {
        let irect = egui::Rect::from_center_size(
            egui::pos2(x + 7.0, rect.center().y),
            egui::vec2(14.0, 14.0),
        );
        paint_icon(painter, irect, icon, fg);
        x += icon_w + gap;
    }
    if let Some(g) = galley {
        painter.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, fg);
    }
    resp
}
