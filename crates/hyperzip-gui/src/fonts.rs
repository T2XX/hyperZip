//! System CJK font loader for crisp Chinese/Japanese/Korean rendering on Windows.

use egui::{Context, FontData, FontDefinitions, FontFamily};
use std::path::Path;

/// Load Windows system CJK fonts (`Microsoft YaHei` / `SimHei` / `Segoe UI`) into `egui`
/// so Chinese/Japanese/Korean UI labels and archive filenames render crisply with zero tofu glyphs.
pub fn configure_system_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
        r"C:\Windows\Fonts\Deng.ttf",
    ];

    for path_str in candidates {
        let p = Path::new(path_str);
        if p.exists() {
            if let Ok(bytes) = std::fs::read(p) {
                fonts
                    .font_data
                    .insert("win_cjk".to_owned(), FontData::from_owned(bytes).into());
                if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
                    prop.insert(0, "win_cjk".to_owned());
                }
                if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
                    mono.push("win_cjk".to_owned());
                }
                break;
            }
        }
    }

    ctx.set_fonts(fonts);
}
