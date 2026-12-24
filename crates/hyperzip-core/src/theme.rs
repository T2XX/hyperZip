//! Material Design 3 seed-color tonal scheme generator (pure Rust, no external deps).
//!
//! Accents, surfaces and semantic colors are all derived from a single
//! `#RRGGBB` seed so every surface stays visually consistent.

/// 8-bit sRGB triplet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// Material 3 color roles computed for one appearance mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct M3ColorScheme {
    pub dark: bool,
    pub primary: Rgb,
    pub on_primary: Rgb,
    pub primary_container: Rgb,
    pub on_primary_container: Rgb,
    pub secondary: Rgb,
    pub secondary_container: Rgb,
    /// Main window background (ground).
    pub surface: Rgb,
    /// Secondary cards / toolbar.
    pub surface_container_low: Rgb,
    /// Panels / table containers.
    pub surface_container: Rgb,
    /// Hover / elevated elements.
    pub surface_container_high: Rgb,
    /// Popups / dropdown menus.
    pub surface_container_highest: Rgb,
    pub on_surface: Rgb,
    pub on_surface_variant: Rgb,
    pub outline: Rgb,
    pub outline_variant: Rgb,
    pub error: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    let h = ((h % 360.0) + 360.0) % 360.0 / 360.0;
    let s = clamp01(s);
    let l = clamp01(l);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h * 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to_u8 = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(to_u8(r1), to_u8(g1), to_u8(b1))
}

/// Convert sRGB to `(hue degrees, saturation, lightness)`.
pub fn rgb_to_hsl(c: Rgb) -> (f32, f32, f32) {
    let r = c.0 as f32 / 255.0;
    let g = c.1 as f32 / 255.0;
    let b = c.2 as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON);
    let h = if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    ((h + 360.0) % 360.0, clamp01(s), l)
}

fn srgb_to_linear(v: u8) -> f32 {
    let v = v as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(c: Rgb) -> f32 {
    0.2126 * srgb_to_linear(c.0) + 0.7152 * srgb_to_linear(c.1) + 0.0722 * srgb_to_linear(c.2)
}

pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn pick_on_color(bg: Rgb, light_fg: Rgb, dark_fg: Rgb) -> Rgb {
    let lc = contrast_ratio(bg, light_fg);
    let dc = contrast_ratio(bg, dark_fg);
    if lc >= dc {
        if lc >= 4.5 {
            light_fg
        } else {
            Rgb(0xff, 0xff, 0xff)
        }
    } else if dc >= 4.5 {
        dark_fg
    } else {
        Rgb(0x00, 0x00, 0x00)
    }
}

pub fn generate_m3_scheme(seed: Rgb, dark: bool) -> M3ColorScheme {
    let (h, s, _l) = rgb_to_hsl(seed);

    if dark {
        let primary = hsl_to_rgb(h, s.clamp(0.45, 0.85), 0.72);
        let on_primary = pick_on_color(
            primary,
            Rgb(0xff, 0xff, 0xff),
            Rgb(0x10, 0x14, 0x18),
        );
        let sn = (s * 0.08).min(0.07);
        M3ColorScheme {
            dark: true,
            primary,
            on_primary,
            primary_container: hsl_to_rgb(h, s.clamp(0.35, 0.75), 0.26),
            on_primary_container: hsl_to_rgb(h, s.clamp(0.45, 0.85), 0.90),
            secondary: hsl_to_rgb(h, (s * 0.30).clamp(0.08, 0.22), 0.76),
            secondary_container: hsl_to_rgb(h, (s * 0.30).clamp(0.08, 0.25), 0.28),
            surface: hsl_to_rgb(h, sn, 0.09),
            surface_container_low: hsl_to_rgb(h, sn, 0.12),
            surface_container: hsl_to_rgb(h, sn, 0.14),
            surface_container_high: hsl_to_rgb(h, sn, 0.18),
            surface_container_highest: hsl_to_rgb(h, sn, 0.22),
            on_surface: hsl_to_rgb(h, sn, 0.91),
            on_surface_variant: hsl_to_rgb(h, sn, 0.66),
            outline: hsl_to_rgb(h, sn, 0.46),
            outline_variant: hsl_to_rgb(h, sn, 0.24),
            error: Rgb(0xff, 0x8a, 0x80),
            ok: Rgb(0x69, 0xdb, 0x7c),
            warn: Rgb(0xff, 0xd4, 0x3b),
        }
    } else {
        let primary = hsl_to_rgb(h, s.clamp(0.45, 0.85), 0.42);
        let on_primary = pick_on_color(
            primary,
            Rgb(0xff, 0xff, 0xff),
            Rgb(0x1a, 0x1a, 0x1a),
        );
        let sn = (s * 0.08).min(0.06);
        M3ColorScheme {
            dark: false,
            primary,
            on_primary,
            primary_container: hsl_to_rgb(h, s.clamp(0.35, 0.80), 0.90),
            on_primary_container: hsl_to_rgb(h, s.clamp(0.40, 0.85), 0.16),
            secondary: hsl_to_rgb(h, (s * 0.32).clamp(0.08, 0.25), 0.40),
            secondary_container: hsl_to_rgb(h, (s * 0.35).clamp(0.08, 0.28), 0.90),
            surface: hsl_to_rgb(h, sn, 0.97),
            surface_container_low: hsl_to_rgb(h, sn, 0.99),
            surface_container: hsl_to_rgb(h, sn, 0.94),
            surface_container_high: hsl_to_rgb(h, sn, 0.91),
            surface_container_highest: hsl_to_rgb(h, sn, 1.00),
            on_surface: hsl_to_rgb(h, sn, 0.11),
            on_surface_variant: hsl_to_rgb(h, sn, 0.34),
            outline: hsl_to_rgb(h, sn, 0.52),
            outline_variant: hsl_to_rgb(h, sn, 0.82),
            error: Rgb(0xc4, 0x2b, 0x1c),
            ok: Rgb(0x0e, 0x7a, 0x0d),
            warn: Rgb(0xb8, 0x95, 0x00),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEDS: &[Rgb] = &[
        Rgb(0x0f, 0x6c, 0xbd),
        Rgb(0x4c, 0xc2, 0xff),
        Rgb(0xff, 0xf5, 0x9d),
        Rgb(0x31, 0x1b, 0x92),
        Rgb(0xff, 0x00, 0x00),
        Rgb(0x00, 0xff, 0x00),
        Rgb(0x00, 0x00, 0xff),
        Rgb(0x64, 0x74, 0x8b),
    ];

    #[test]
    fn primary_on_primary_contrast_light_and_dark() {
        for &seed in SEEDS {
            let light = generate_m3_scheme(seed, false);
            let dark = generate_m3_scheme(seed, true);
            let lc = contrast_ratio(light.primary, light.on_primary);
            let dc = contrast_ratio(dark.primary, dark.on_primary);
            assert!(
                lc >= 4.5,
                "light contrast {lc:.2} < 4.5 for seed {:?}",
                seed
            );
            assert!(
                dc >= 4.5,
                "dark contrast {dc:.2} < 4.5 for seed {:?}",
                seed
            );
        }
    }

    #[test]
    fn hue_round_trip() {
        let (h, s, l) = rgb_to_hsl(Rgb(0x0f, 0x6c, 0xbd));
        let back = hsl_to_rgb(h, s, l);
        assert_eq!(back, Rgb(0x0f, 0x6c, 0xbd));
    }
}
