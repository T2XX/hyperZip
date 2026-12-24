//! HyperZip design tokens and widget helpers.
//!
//! Single source of truth for the palette, radii, typography and control metrics
//! used across the whole application.

use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Id, Margin, Response, RichText, Sense,
    Stroke, StrokeKind, TextStyle, Visuals,
};
use hyperzip_core::config::HyperConfig;
use hyperzip_core::theme::{generate_m3_scheme, Rgb};

/// Native window backdrop applied behind the translucent UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowMaterial {
    None,
    Mica,
    MicaAlt,
    Acrylic,
}

/// Legacy preset ids kept only for accent-seed compatibility with old config files.
#[derive(Clone, Copy)]
pub struct ThemePreset {
    pub id: &'static str,
    pub accent: Option<&'static str>,
}

pub const PRESETS: [ThemePreset; 9] = [
    ThemePreset { id: "win11-mica", accent: None },
    ThemePreset { id: "translucent-glass", accent: None },
    ThemePreset { id: "mica-alt", accent: None },
    ThemePreset { id: "nord-frost", accent: Some("#88c0d0") },
    ThemePreset { id: "catppuccin-mocha", accent: Some("#cba6f7") },
    ThemePreset { id: "ocean-breeze", accent: Some("#0ea5e9") },
    ThemePreset { id: "warm-paper", accent: Some("#c26d3a") },
    ThemePreset { id: "compact-geek", accent: None },
    ThemePreset { id: "soft-frost", accent: None },
];

pub fn preset_by_id(id: &str) -> &'static ThemePreset {
    PRESETS
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(id.trim()))
        .unwrap_or(&PRESETS[0])
}

/// Semantic design tokens derived from the active M3 scheme and mode.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Window frame / ground.
    pub bg: Color32,
    /// Panel surface.
    pub surface: Color32,
    pub raised: Color32,
    /// Floating layers: menus, popups, dialogs.
    pub overlay: Color32,
    pub input_bg: Color32,
    /// Default secondary button surface.
    pub btn_bg: Color32,
    pub faint: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    /// State hover / press overlays.
    pub wash: Color32,
    pub wash_strong: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_subtle: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_active: Color32,
    pub accent_soft: Color32,
    pub selection: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub folder: Color32,
    pub radius: u8,
    pub radius_sm: u8,
    pub radius_lg: u8,
    pub radius_xs: u8,
}

pub fn parse_hex_color(input: &str) -> Option<Color32> {
    let s = input.trim().trim_start_matches('#');
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        return Some(Color32::from_rgb(r, g, b));
    }
    None
}

pub fn color_to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8 };
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    let a = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn rgb_to_color(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

/// Resolve the M3 seed color from explicit accent override, Windows accent, preset accent, or fallback.
pub fn resolve_seed(cfg: &HyperConfig, dark: bool) -> Rgb {
    if let Some(c) = parse_hex_color(&cfg.theme_accent) {
        return Rgb(c.r(), c.g(), c.b());
    }
    if cfg.theme_sync_system_accent {
        if let Some((r, g, b)) = hyperzip_win::theme::system_accent_color() {
            return Rgb(r, g, b);
        }
    }
    if let Some(hex) = preset_by_id(&cfg.theme_preset).accent {
        if let Some(c) = parse_hex_color(hex) {
            return Rgb(c.r(), c.g(), c.b());
        }
    }
    if dark {
        Rgb(0x4c, 0xc2, 0xff)
    } else {
        Rgb(0x0f, 0x6c, 0xbd)
    }
}

fn theme_tint_colors(tint: &str, dark: bool, accent: Color32) -> (Color32, Color32) {
    let neutral_bg = if dark {
        Color32::from_rgb(32, 32, 36)
    } else {
        Color32::from_rgb(243, 243, 243)
    };
    let neutral_surface = if dark {
        Color32::from_rgb(44, 44, 50)
    } else {
        Color32::from_rgb(255, 255, 255)
    };
    match tint.trim().to_ascii_lowercase().as_str() {
        "accent" | "follow-accent" | "follow_accent" => (
            mix(neutral_bg, accent, if dark { 0.16 } else { 0.08 }),
            mix(neutral_surface, accent, if dark { 0.10 } else { 0.05 }),
        ),
        "deep-blue" | "deep_blue" | "deepblue" => {
            if dark {
                (Color32::from_rgb(18, 22, 30), Color32::from_rgb(32, 38, 52))
            } else {
                (
                    Color32::from_rgb(235, 242, 252),
                    Color32::from_rgb(250, 252, 255),
                )
            }
        }
        "frost" => {
            if dark {
                (Color32::from_rgb(46, 52, 64), Color32::from_rgb(59, 66, 82))
            } else {
                (
                    Color32::from_rgb(236, 239, 244),
                    Color32::from_rgb(248, 250, 252),
                )
            }
        }
        "warm-paper" | "warm_paper" | "paper" => {
            if dark {
                (Color32::from_rgb(38, 33, 27), Color32::from_rgb(51, 45, 38))
            } else {
                (
                    Color32::from_rgb(246, 241, 233),
                    Color32::from_rgb(253, 250, 245),
                )
            }
        }
        _ => (neutral_bg, neutral_surface),
    }
}

pub fn palette(cfg: &HyperConfig, dark: bool, translucent: bool) -> Palette {
    let seed = resolve_seed(cfg, dark);
    let m = generate_m3_scheme(seed, dark);
    let primary = rgb_to_color(m.primary);

    let (bg_base, surface_low) = theme_tint_colors(&cfg.theme_tint, dark, primary);
    let (surface_mid, surface_high, surface_highest) = if dark {
        (
            mix(surface_low, Color32::WHITE, 0.04),
            mix(surface_low, Color32::WHITE, 0.08),
            mix(surface_low, Color32::WHITE, 0.12),
        )
    } else {
        (
            surface_low,
            mix(surface_low, Color32::BLACK, 0.03),
            surface_low,
        )
    };
    let primary = rgb_to_color(m.primary);
    let on_surface = rgb_to_color(m.on_surface);

    let (bg_a, surface_a, raised_a, overlay_a) = if translucent {
        let bg_a = cfg.theme_opacity.clamp(0.25, 1.0);
        if dark {
            (bg_a, (bg_a + 0.06).min(1.0), (bg_a + 0.12).min(1.0), 0.96)
        } else {
            (bg_a, (bg_a + 0.15).min(1.0), (bg_a + 0.25).min(1.0), 0.98)
        }
    } else {
        (1.0, 1.0, 1.0, 1.0)
    };

    let accent_hover = mix(primary, if dark { Color32::WHITE } else { Color32::BLACK }, 0.14);
    let accent_active = mix(primary, if dark { Color32::WHITE } else { Color32::BLACK }, 0.26);
    let selection = with_alpha(rgb_to_color(m.primary_container), if dark { 0.80 } else { 0.86 });
    let accent_soft = mix(surface_low, primary, if dark { 0.22 } else { 0.12 });

    let radius = cfg.theme_radius.clamp(0, 24);
    let radius_sm = radius.saturating_sub(4).max(if radius == 0 { 0 } else { 2 });
    let radius_lg = radius.saturating_add(4).min(24);
    let radius_xs = (radius / 2).min(6);

    let ink = if dark { Color32::WHITE } else { Color32::from_rgb(15, 15, 15) };
    let border = with_alpha(ink, 0.10);
    let border_strong = with_alpha(ink, if dark { 0.20 } else { 0.28 });
    let btn_bg = if dark {
        mix(surface_low, Color32::WHITE, 0.06)
    } else {
        Color32::from_rgb(248, 248, 250)
    };

    Palette {
        dark,
        bg: with_alpha(bg_base, bg_a),
        surface: with_alpha(surface_low, surface_a),
        raised: with_alpha(surface_mid, raised_a),
        overlay: with_alpha(surface_highest, overlay_a),
        input_bg: with_alpha(surface_mid, if translucent { surface_a.min(0.92) } else { 1.0 }),
        btn_bg,
        faint: with_alpha(surface_mid, surface_a),
        border,
        border_strong,
        wash: with_alpha(surface_high, if translucent { surface_a.min(0.90) } else { 1.0 }),
        wash_strong: with_alpha(surface_highest, if translucent { 0.92 } else { 1.0 }),
        text: on_surface,
        text_muted: rgb_to_color(m.on_surface_variant),
        text_subtle: with_alpha(on_surface, if dark { 0.42 } else { 0.46 }),
        accent: primary,
        accent_hover,
        accent_active,
        accent_soft,
        selection,
        on_accent: rgb_to_color(m.on_primary),
        danger: rgb_to_color(m.error),
        ok: rgb_to_color(m.ok),
        warn: rgb_to_color(m.warn),
        folder: if dark {
            Color32::from_rgb(0xe8, 0xa3, 0x3d)
        } else {
            Color32::from_rgb(0xc0, 0x82, 0x2a)
        },
        radius,
        radius_sm,
        radius_lg,
        radius_xs,
    }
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

pub fn search_bar_colors(
    cfg: &HyperConfig,
    dark: bool,
    translucent: bool,
) -> (Color32, Color32, Color32) {
    let pal = palette(cfg, dark, translucent);
    (pal.input_bg, pal.border, pal.accent)
}

/// Apply the selected preset, accent color, radii and typography to egui visuals & spacing.
pub fn apply_theme(ctx: &Context, cfg: &HyperConfig, dark: bool, translucent: bool) {
    let p = palette(cfg, dark, translucent);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };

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
        color: if dark { Color32::from_black_alpha(140) } else { Color32::from_black_alpha(60) },
    };
    v.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: if dark { Color32::from_black_alpha(110) } else { Color32::from_black_alpha(40) },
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
        (TextStyle::Button, FontId::new((base - 1.5).max(10.5), prop.clone())),
        (TextStyle::Small, FontId::new((base - 2.5).max(10.0), prop)),
        (TextStyle::Monospace, FontId::new((base - 2.0).max(10.0), mono)),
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

pub fn row_height(cfg: &HyperConfig) -> f32 {
    cfg.theme_row_height.clamp(22, 44) as f32
}

/// Accent color for the given appearance, used by widgets with hardcoded accents.
pub fn accent(cfg: &HyperConfig, dark: bool) -> Color32 {
    palette(cfg, dark, false).accent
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
pub fn apply_window_material(
    frame: &eframe::Frame,
    material: WindowMaterial,
    dark: bool,
) -> bool {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let _ = window_vibrancy::clear_mica(frame);
        let _ = window_vibrancy::clear_tabbed(frame);
        let _ = window_vibrancy::clear_acrylic(frame);

        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::Win32(w) = handle.as_raw() {
                let hwnd = w.hwnd.get() as isize;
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
                line((7.0 + cs * 4.2, 7.0 + sn * 4.2), (7.0 + cs * 5.8, 7.0 + sn * 5.8), stroke);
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
                let a = -std::f32::consts::FRAC_PI_2
                    + std::f32::consts::PI * i as f32 / 12.0;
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
// Arke / Fluent 2 surfaces, settings cards and popup controls
// ===========================================================================

pub fn window_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(pal.overlay)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(pal.radius_lg))
        .inner_margin(Margin::same(14))
        .shadow(egui::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: if pal.dark {
                Color32::from_black_alpha(140)
            } else {
                Color32::from_black_alpha(60)
            },
        })
}

/// Standard-aligned modal header (`.hz-modal-header`): left-aligned headline
/// title with a secondary close button on the right. Returns true on close.
pub fn modal_header(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    close_label: &str,
) -> bool {
    let mut close_clicked = false;
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, 32.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(RichText::new(title).heading().strong().color(pal.text));
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if btn(ui, pal, Btn::new(close_label)).clicked() {
                        close_clicked = true;
                    }
                },
            );
        },
    );
    close_clicked
}

/// Single shared Lite popup shell (`.hz-modal` chrome): a centered, fixed,
/// non-movable overlay window with the standard frame padding (16px horizontal
/// / 12px vertical). Every Lite popup must route through this — directly for
/// popups with custom headers, or via [`modal`] for the standard title/close
/// header — so all margins stay in sync. `add_contents` receives the padded
/// body ui; `width` is the exact outer window width.
pub fn modal_shell(
    ctx: &Context,
    id: &'static str,
    pal: &Palette,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Window::new(id)
        .id(Id::new(id))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(width)
        .frame(window_frame(pal).inner_margin(Margin::symmetric(16, 12)))
        .show(ctx, add_contents);
}

/// Encapsulated Standard modal popup (`.hz-modal` + `.hz-modal-header`): the
/// shared [`modal_shell`] chrome plus a title/close header with the shared
/// 8px gap between header and content. Returns `true` when the header close
/// button was clicked.
pub fn modal(
    ctx: &Context,
    id: &'static str,
    pal: &Palette,
    title: &str,
    close_label: &str,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut close_clicked = false;
    modal_shell(ctx, id, pal, width, |ui| {
        close_clicked = modal_header(ui, pal, title, close_label);
        ui.add_space(8.0);
        add_contents(ui);
    });
    close_clicked
}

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
        egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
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
    opts.width.unwrap_or(natural.max(opts.min_width.unwrap_or(0.0)))
}

pub fn settings_section_header(ui: &mut egui::Ui, pal: &Palette, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).size(12.5).strong().color(pal.text_muted));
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
    ui.painter().rect_filled(rect, 0.0, with_alpha(pal.border, 0.55));
    ui.add_space(4.0);
}

/// Standard-aligned modal width: 92vw capped at `max_w`, floored at 280.
pub fn modal_width(ctx: &Context, max_w: f32) -> f32 {
    (ctx.screen_rect().width() * 0.92).min(max_w).max(280.0)
}

/// Standard-aligned modal body max height: 86vh minus reserved header/footer.
#[allow(dead_code)]
pub fn modal_body_max_height(ctx: &Context, reserve_h: f32) -> f32 {
    (ctx.screen_rect().height() * 0.86 - reserve_h).max(140.0)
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
                let icon_rect = egui::Rect::from_center_size(irect.center(), egui::vec2(16.0, 16.0));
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
        painter.rect_stroke(rect, card_r, Stroke::new(2.0_f32, pal.accent), StrokeKind::Inside);
    } else {
        painter.rect_stroke(rect, card_r, Stroke::new(1.0_f32, pal.border), StrokeKind::Inside);
    }

    let thumb = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::vec2(80.0, 40.0));
    let draw_thumb = |p: &egui::Painter, r: egui::Rect, light: bool, accent: Color32| {
        let (bg_c, ink_c) = if light {
            (Color32::from_rgb(250, 250, 252), Color32::from_rgb(36, 40, 48))
        } else {
            (Color32::from_rgb(24, 26, 32), Color32::from_rgb(222, 228, 238))
        };
        p.rect_filled(r, CornerRadius::same(4), bg_c);
        let nav = egui::Rect::from_min_size(r.min + egui::vec2(4.0, 4.0), egui::vec2(9.0, r.height() - 8.0));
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
            let right = egui::Rect::from_min_max(
                egui::pos2(thumb.center().x, thumb.min.y),
                thumb.max,
            );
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
        painter.circle_stroke(center, 12.0, Stroke::new(2.0_f32, with_alpha(Color32::WHITE, 0.35)));
    }
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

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
    painter.rect_filled(rect, radius, if hovered || open { pal.wash } else { pal.surface });
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0_f32,
            if open || hovered { pal.border_strong } else { pal.border },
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
        ..Default::default()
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
                        let ig = ipainter.layout_no_wrap(
                            (*text).to_string(),
                            font.clone(),
                            pal.text,
                        );
                        ipainter.galley(
                            egui::pos2(irect.left() + item_text_x, irect.center().y - ig.size().y / 2.0),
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

// ===========================================================================
// Standard (`.hz-btn` / `.hz-pill`) styled controls
// ===========================================================================

/// Compact Fluent-style slider: 4 px track, 14 px solid round thumb, and a
/// right-aligned monospace value label (e.g. `78%`, `12 px`).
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
    /// Pill-shaped radius (`.hz-radius-pill`), e.g. preview mode buttons.
    pub pill: bool,
    pub min_width: Option<f32>,
    /// Exact button width; the label is elided with `…` when it overflows.
    pub width: Option<f32>,
    /// Left-align label (recent list rows / menu items).
    pub align_left: bool,
}

impl<'a> Btn<'a> {
    pub fn new(label: &'a str) -> Self {
        Self { label, enabled: true, ..Default::default() }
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
    pub fn pill(mut self) -> Self {
        self.pill = true;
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
    let text_color = if opts.primary { pal.on_accent } else { pal.text };
    let (pad_x, pad_y, min_h): (f32, f32, f32) =
        if opts.small { (12.0, 4.0, 26.0) } else { (14.0, 6.0, 32.0) };
    let icon_size = 14.0;
    let gap = 6.0;

    let font = FontId::new(font_size, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(opts.label.to_string(), font.clone(), text_color);
    let badge_galley = opts.badge.filter(|b| !b.is_empty()).map(|b| {
        ui.painter().layout_no_wrap(b.to_string(), FontId::new(11.0, FontFamily::Proportional), pal.on_accent)
    });
    let badge_w = badge_galley
        .as_ref()
        .map(|g| 4.0 + (g.size().x + 10.0).max(18.0))
        .unwrap_or(0.0);
    let icon_w = if opts.icon.is_some() { icon_size + gap } else { 0.0 };
    let mut galley = galley;
    let mut content_w = icon_w + galley.size().x + badge_w;
    let w = opts
        .width
        .unwrap_or_else(|| (content_w + pad_x * 2.0).max(opts.min_width.unwrap_or(0.0)));
    if let Some(max_w) = opts.width {
        let avail = max_w - pad_x * 2.0 - icon_w - badge_w;
        if avail > 0.0 && galley.size().x > avail {
            let mut job =
                egui::text::LayoutJob::simple(opts.label.to_string(), font.clone(), text_color, avail);
            job.wrap = egui::text::TextWrapping::truncate_at_width(avail);
            galley = ui.painter().layout_job(job);
            content_w = icon_w + galley.size().x + badge_w;
        }
    }
    let h = min_h;

    let sense = if opts.enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), sense);
    let hovered = opts.enabled && resp.hovered();
    let pressed = opts.enabled && resp.is_pointer_button_down_on();
    let radius = if opts.pill {
        CornerRadius::same(255)
    } else {
        CornerRadius::same(pal.radius)
    };
    let _ = pad_y;

    let (fill, stroke_color, fg) = if opts.primary {
        let fill = if pressed {
            pal.accent_active
        } else if hovered {
            pal.accent_hover
        } else {
            pal.accent
        };
        (fill, Color32::TRANSPARENT, if opts.enabled { pal.on_accent } else { with_alpha(pal.on_accent, 0.45) })
    } else if opts.active {
        (
            pal.accent_soft,
            pal.accent,
            if opts.enabled { pal.accent } else { pal.text_subtle },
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
        let fg = if opts.enabled { pal.text } else { pal.text_subtle };
        (fill, stroke_color, fg)
    };

    let painter = ui.painter().clone();
    let faded = |c: Color32| if opts.enabled { c } else { with_alpha(c, c.a() as f32 / 255.0 * 0.45) };
    painter.rect_filled(rect, radius, if opts.primary { faded(fill) } else { fill });
    if stroke_color != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, if opts.primary { faded(stroke_color) } else { stroke_color }),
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
        painter.rect_filled(brect, 9.0, if opts.primary { faded(pal.accent) } else { pal.accent });
        painter.galley(
            egui::pos2(brect.center().x - bg.size().x / 2.0, brect.center().y - bg.size().y / 2.0),
            bg,
            if opts.enabled { pal.on_accent } else { with_alpha(pal.on_accent, 0.45) },
        );
    }
    resp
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
        egui::pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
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
            .interact(cell, Id::new(("hz_seg", i)).with(&labels[i]), Sense::click())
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
            egui::pos2(
                cx + icon_s + igap,
                cell.center().y - galley.size().y / 2.0,
            ),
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
    for i in 0..3 {
        let g = painter.layout_no_wrap(hints[i].to_string(), hint_font.clone(), pal.text_muted);
        let chip = egui::Rect::from_center_size(
            egui::pos2(hint_rect.left() + col_w * (i as f32 + 0.5), hint_rect.center().y),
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
            egui::pos2(rect.right() - caret_w - 8.0, rect.center().y - caret_w / 2.0),
            egui::vec2(caret_w, caret_w),
        ),
        Icon::ChevronDown,
        if has_value { pal.accent } else { pal.text_muted },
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
        let inner_w = (widest + 20.0 + 24.0).max(152.0 - 12.0).min(screen.width() - 60.0);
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
                        let ig = ui.painter().layout_no_wrap(
                            (*text).to_string(),
                            font.clone(),
                            color,
                        );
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

/// Transparent text/icon trigger (`.hz-search-opts-btn`).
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
    let galley = label.map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), pal.text_muted));
    let gap = 5.0;
    let icon_w = if icon.is_some() { 14.0 } else { 0.0 };
    let label_w = galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let content_w = icon_w + if icon.is_some() && galley.is_some() { gap } else { 0.0 } + label_w;
    let w = content_w + pad_x * 2.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, height), sense);
    let hovered = enabled && resp.hovered();
    let mut fg = if active || hovered { pal.accent } else { pal.text_muted };
    if !enabled {
        fg = with_alpha(fg, 0.45);
    }
    let painter = ui.painter();
    if active || hovered {
        painter.rect_filled(rect, CornerRadius::same(pal.radius_sm), pal.wash_strong);
    }
    let mut x = rect.center().x - content_w / 2.0;
    if let Some(icon) = icon {
        let irect = egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), egui::vec2(14.0, 14.0));
        paint_icon(painter, irect, icon, fg);
        x += icon_w + gap;
    }
    if let Some(g) = galley {
        painter.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, fg);
    }
    resp
}

// ===========================================================================
// Entry glyphs
// ===========================================================================

/// Small painted icon geometry shared by the entry table and dialogs.
pub fn paint_file_glyph(painter: &egui::Painter, rect: egui::Rect, color: Color32, filled: bool) {
    let s = rect.width().min(rect.height()) / 16.0;
    let body = egui::Rect::from_min_size(rect.min + egui::vec2(3.0 * s, 1.5 * s), egui::vec2(10.0 * s, 13.0 * s));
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
    let tab = egui::Rect::from_min_size(rect.min + egui::vec2(2.0 * s, 2.5 * s), egui::vec2(6.0 * s, 3.0 * s));
    painter.rect_filled(tab, 1.0 * s, with_alpha(color, 0.55));
    let body = egui::Rect::from_min_size(rect.min + egui::vec2(2.0 * s, 4.5 * s), egui::vec2(12.0 * s, 9.5 * s));
    painter.rect_filled(body, 1.5 * s, with_alpha(color, 0.16));
    painter.rect_stroke(
        body,
        1.5 * s,
        Stroke::new(1.2 * s, color),
        StrokeKind::Inside,
    );
}
