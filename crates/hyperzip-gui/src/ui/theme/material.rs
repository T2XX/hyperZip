use super::palette::palette;
use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Visuals,
};
use hyperzip_core::config::HyperConfig;

/// Native window backdrop applied behind the translucent UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowMaterial {
    None,
    Mica,
    MicaAlt,
    Acrylic,
}

/// Resolve window backdrop material from config (`""` defaults to Mica).
pub fn effective_material(cfg: &HyperConfig) -> WindowMaterial {
    match cfg.theme_material.trim().to_ascii_lowercase().as_str() {
        "mica-alt" | "mica_alt" | "micaalt" | "tabbed" => WindowMaterial::MicaAlt,
        "acrylic" => WindowMaterial::Acrylic,
        "none" | "opaque" | "solid" => WindowMaterial::None,
        _ => WindowMaterial::Mica,
    }
}

/// Apply the selected preset, accent color, radii and typography to egui visuals & spacing.
pub fn apply_theme(ctx: &Context, cfg: &HyperConfig, dark: bool, translucent: bool) {
    let p = palette(cfg, dark, translucent);
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    v.dark_mode = dark;
    v.panel_fill = p.bg;
    v.window_fill = p.overlay;
    v.extreme_bg_color = p.input_bg;
    v.code_bg_color = p.faint;
    v.faint_bg_color = p.wash;
    v.window_stroke = Stroke::new(1.0_f32, p.border_strong);
    v.window_corner_radius = CornerRadius::same(p.radius_lg);
    v.menu_corner_radius = CornerRadius::same(p.radius);
    v.window_shadow = egui::Shadow {
        offset: [0, 12],
        blur: 32,
        spread: 0,
        color: if dark {
            Color32::from_black_alpha(140)
        } else {
            Color32::from_black_alpha(60)
        },
    };
    v.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: if dark {
            Color32::from_black_alpha(110)
        } else {
            Color32::from_black_alpha(40)
        },
    };

    let r = CornerRadius::same(p.radius);
    let rs = CornerRadius::same(p.radius_sm);

    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.weak_bg_fill = p.faint;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.corner_radius = r;

    v.widgets.inactive.bg_fill = p.btn_bg;
    v.widgets.inactive.weak_bg_fill = p.btn_bg;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.corner_radius = rs;

    v.widgets.hovered.bg_fill = p.wash;
    v.widgets.hovered.weak_bg_fill = p.wash;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.corner_radius = rs;

    v.widgets.active.bg_fill = p.accent_soft;
    v.widgets.active.weak_bg_fill = p.accent_soft;
    v.widgets.active.bg_stroke = Stroke::new(1.5_f32, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.active.corner_radius = rs;

    v.widgets.open.bg_fill = p.raised;
    v.widgets.open.weak_bg_fill = p.raised;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.open.corner_radius = r;

    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0_f32, p.text);
    v.striped = false;
    v.slider_trailing_fill = true;

    ctx.set_visuals(v);

    let mut style = (*ctx.style()).clone();
    let prop = FontFamily::Proportional;
    let mono = FontFamily::Monospace;
    let base = cfg.ui_font_size.clamp(11.0, 18.0);
    style.text_styles = [
        (TextStyle::Heading, FontId::new(base + 8.5, prop.clone())),
        (TextStyle::Body, FontId::new(base, prop.clone())),
        (
            TextStyle::Button,
            FontId::new((base - 1.5).max(10.5), prop.clone()),
        ),
        (TextStyle::Small, FontId::new((base - 2.5).max(10.0), prop)),
        (
            TextStyle::Monospace,
            FontId::new((base - 2.0).max(10.0), mono),
        ),
    ]
    .into();
    // Material compact metrics: wide hit targets (≥32px control height),
    // tight gaps between elements (4–6px).
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(16.0, 7.0);
    style.spacing.interact_size = egui::vec2(40.0, 32.0);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.menu_margin = Margin::same(4);
    style.spacing.indent = 16.0;
    ctx.set_style(style);
}

/// Explicitly request Windows 11 native rounded window corners through DWM
/// (`DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`).
#[cfg(windows)]
fn apply_rounded_corners(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };

    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as _),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const _,
            std::mem::size_of_val(&pref) as u32,
        );
    }
}

/// Apply the native window backdrop for a preset. Returns `true` when the material
/// is actually active (Windows 11 Mica / Mica Alt, or Acrylic on Windows 10+).
pub fn apply_window_material(frame: &eframe::Frame, material: WindowMaterial, dark: bool) -> bool {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let _ = window_vibrancy::clear_mica(frame);
        let _ = window_vibrancy::clear_tabbed(frame);
        let _ = window_vibrancy::clear_acrylic(frame);

        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::Win32(w) = handle.as_raw() {
                let hwnd = w.hwnd.get();
                hyperzip_win::theme::apply_dark_titlebar(hwnd, dark);
                apply_rounded_corners(hwnd);
            }
        }

        match material {
            WindowMaterial::None => false,
            WindowMaterial::Mica => window_vibrancy::apply_mica(frame, Some(dark)).is_ok(),
            WindowMaterial::MicaAlt => window_vibrancy::apply_tabbed(frame, Some(dark)).is_ok(),
            WindowMaterial::Acrylic => {
                let tint = if dark {
                    Some((12, 16, 24, 24))
                } else {
                    Some((242, 246, 255, 42))
                };
                window_vibrancy::apply_acrylic(frame, tint).is_ok()
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (frame, material, dark);
        false
    }
}
