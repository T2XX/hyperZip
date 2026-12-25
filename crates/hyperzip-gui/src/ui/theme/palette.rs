use egui::Color32;
use hyperzip_core::config::HyperConfig;
use hyperzip_core::theme::{generate_m3_scheme, Rgb};

/// Legacy preset ids kept only for accent-seed compatibility with old config files.
#[derive(Clone, Copy)]
pub struct ThemePreset {
    pub id: &'static str,
    pub accent: Option<&'static str>,
}

pub const PRESETS: [ThemePreset; 9] = [
    ThemePreset {
        id: "win11-mica",
        accent: None,
    },
    ThemePreset {
        id: "translucent-glass",
        accent: None,
    },
    ThemePreset {
        id: "mica-alt",
        accent: None,
    },
    ThemePreset {
        id: "nord-frost",
        accent: Some("#88c0d0"),
    },
    ThemePreset {
        id: "catppuccin-mocha",
        accent: Some("#cba6f7"),
    },
    ThemePreset {
        id: "ocean-breeze",
        accent: Some("#0ea5e9"),
    },
    ThemePreset {
        id: "warm-paper",
        accent: Some("#c26d3a"),
    },
    ThemePreset {
        id: "compact-geek",
        accent: None,
    },
    ThemePreset {
        id: "soft-frost",
        accent: None,
    },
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
    let lerp = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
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

    let accent_hover = mix(
        primary,
        if dark { Color32::WHITE } else { Color32::BLACK },
        0.14,
    );
    let accent_active = mix(
        primary,
        if dark { Color32::WHITE } else { Color32::BLACK },
        0.26,
    );
    let selection = with_alpha(
        rgb_to_color(m.primary_container),
        if dark { 0.80 } else { 0.86 },
    );
    let accent_soft = mix(surface_low, primary, if dark { 0.22 } else { 0.12 });

    let radius = cfg.theme_radius.clamp(0, 24);
    let radius_sm = radius
        .saturating_sub(4)
        .max(if radius == 0 { 0 } else { 2 });
    let radius_lg = radius.saturating_add(4).min(24);
    let radius_xs = (radius / 2).min(6);

    let ink = if dark {
        Color32::WHITE
    } else {
        Color32::from_rgb(15, 15, 15)
    };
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
        input_bg: with_alpha(
            surface_mid,
            if translucent {
                surface_a.min(0.92)
            } else {
                1.0
            },
        ),
        btn_bg,
        faint: with_alpha(surface_mid, surface_a),
        border,
        border_strong,
        wash: with_alpha(
            surface_high,
            if translucent {
                surface_a.min(0.90)
            } else {
                1.0
            },
        ),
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

pub fn search_bar_colors(
    cfg: &HyperConfig,
    dark: bool,
    translucent: bool,
) -> (Color32, Color32, Color32) {
    let pal = palette(cfg, dark, translucent);
    (pal.input_bg, pal.border, pal.accent)
}

pub fn row_height(cfg: &HyperConfig) -> f32 {
    cfg.theme_row_height.clamp(22, 44) as f32
}

/// Accent color for the given appearance, used by widgets with hardcoded accents.
pub fn accent(cfg: &HyperConfig, dark: bool) -> Color32 {
    palette(cfg, dark, false).accent
}
