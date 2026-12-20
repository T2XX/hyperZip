//! Built-in lightweight instant previewer (PRD Section 4.4.2):
//! - Syntax-highlighted source code & text (`syntect`), JSON/XML auto-pretty-print
//! - Markdown viewer
//! - Image viewer (PNG, JPG, WebP, GIF, BMP, ICO) & SVG preview
//! - Hex + ASCII fallback viewer for binary files

use egui::text::LayoutJob;
use egui::{Color32, ColorImage, Context, FontId, ScrollArea, TextFormat, TextureHandle, Ui};
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Style, ThemeSet};
use syntect::parsing::SyntaxSet;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme_set() -> &'static ThemeSet {
    THEME_SET.get_or_init(ThemeSet::load_defaults)
}

/// Prepared preview content ready for immediate zero-allocation frame rendering.
pub enum PreviewContent {
    Text {
        filename: String,
        extension: String,
        content: String,
        is_markdown: bool,
        truncated: bool,
    },
    Image {
        filename: String,
        texture: TextureHandle,
        width: usize,
        height: usize,
    },
    BinaryHex {
        filename: String,
        hex_dump: String,
        total_len: usize,
    },
    Error(String),
}

/// Maximum preview size loaded into memory (4 MiB).
pub const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

/// Build a `PreviewContent` from raw extracted bytes without touching disk.
pub fn build_preview(
    ctx: &Context,
    entry_path: &str,
    raw: &[u8],
    full_entry_size: u64,
) -> PreviewContent {
    let ext = std::path::Path::new(entry_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // 1. Image formats (PNG, JPG, WebP, GIF, BMP, ICO)
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico"
    ) {
        if let Ok(img) = image::load_from_memory(raw) {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            let tex = ctx.load_texture(
                format!("preview_{entry_path}"),
                color_img,
                egui::TextureOptions::LINEAR,
            );
            return PreviewContent::Image {
                filename: entry_path.to_string(),
                texture: tex,
                width: size[0],
                height: size[1],
            };
        }
    }

    // 2. Text / Code / JSON / XML / SVG / Markdown
    let looks_text = matches!(
        ext.as_str(),
        "txt" | "md" | "markdown" | "rs" | "c" | "h" | "cpp" | "hpp" | "py" | "js" | "ts"
            | "tsx" | "jsx" | "json" | "toml" | "yaml" | "yml" | "xml" | "svg" | "html"
            | "htm" | "css" | "scss" | "sql" | "sh" | "ps1" | "bat" | "cmd" | "ini" | "cfg"
            | "conf" | "log" | "csv" | "go" | "java" | "kt" | "cs" | "rb" | "php" | "lua"
            | "zig" | "gitignore" | "env"
    ) || is_likely_utf8_text(raw);

    if looks_text {
        let mut text = String::from_utf8_lossy(raw).into_owned();
        // Pretty-format JSON for readability
        if ext == "json" {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                    text = pretty;
                }
            }
        }
        let truncated = full_entry_size > raw.len() as u64;
        return PreviewContent::Text {
            filename: entry_path.to_string(),
            extension: ext.clone(),
            content: text,
            is_markdown: ext == "md" || ext == "markdown",
            truncated,
        };
    }

    // 3. Binary Hex + ASCII fallback (first 8 KiB)
    let dump_len = raw.len().min(8192);
    let mut hex_dump = String::with_capacity(dump_len * 4);
    for (row, chunk) in raw[..dump_len].chunks(16).enumerate() {
        let offset = row * 16;
        hex_dump.push_str(&format!("{offset:08X}  "));
        for i in 0..16 {
            if i < chunk.len() {
                hex_dump.push_str(&format!("{:02X} ", chunk[i]));
            } else {
                hex_dump.push_str("   ");
            }
            if i == 7 {
                hex_dump.push(' ');
            }
        }
        hex_dump.push_str(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                '.'
            };
            hex_dump.push(ch);
        }
        hex_dump.push_str("|\n");
    }

    PreviewContent::BinaryHex {
        filename: entry_path.to_string(),
        hex_dump,
        total_len: full_entry_size as usize,
    }
}

fn is_likely_utf8_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let probe = &bytes[..bytes.len().min(2048)];
    if probe.contains(&0) {
        return false;
    }
    std::str::from_utf8(probe).is_ok()
}

/// Render a `PreviewContent` inside the preview pane or modal.
pub fn render_preview(ui: &mut Ui, preview: &PreviewContent, dark_mode: bool) {
    match preview {
        PreviewContent::Image {
            filename,
            texture,
            width,
            height,
        } => {
            ui.horizontal(|ui| {
                ui.strong(filename);
                ui.label(format!("({width} x {height} px)"));
            });
            ui.separator();
            ScrollArea::both().show(ui, |ui| {
                let avail = ui.available_size();
                let w = (*width as f32).max(1.0);
                let h = (*height as f32).max(1.0);
                let scale = (avail.x / w).min(avail.y / h).min(1.0).max(0.1);
                ui.image((texture.id(), egui::vec2(w * scale, h * scale)));
            });
        }
        PreviewContent::Text {
            filename,
            extension,
            content,
            is_markdown,
            truncated,
        } => {
            ui.horizontal(|ui| {
                ui.strong(filename);
                if *truncated {
                    ui.colored_label(
                        Color32::from_rgb(230, 170, 50),
                        "(预览截断至前 4 MB)",
                    );
                }
            });
            ui.separator();

            ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if *is_markdown {
                        render_simple_markdown(ui, content);
                    } else {
                        let job = highlight_code_to_layout_job(content, extension, dark_mode);
                        ui.label(job);
                    }
                });
        }
        PreviewContent::BinaryHex {
            filename,
            hex_dump,
            total_len,
        } => {
            ui.horizontal(|ui| {
                ui.strong(filename);
                ui.label(format!("(二进制十六进制视图，总大小 {total_len} B，显示前 8 KB)"));
            });
            ui.separator();
            ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(hex_dump).monospace().size(12.0),
                        )
                        .selectable(true),
                    );
                });
        }
        PreviewContent::Error(err) => {
            ui.colored_label(Color32::from_rgb(230, 80, 80), format!("预览失败: {err}"));
        }
    }
}

fn highlight_code_to_layout_job(code: &str, ext: &str, dark_mode: bool) -> LayoutJob {
    let ss = syntax_set();
    let ts = theme_set();
    let theme_name = if dark_mode {
        "base16-ocean.dark"
    } else {
        "base16-ocean.light"
    };
    let theme = &ts.themes[theme_name];
    let syntax = ss
        .find_syntax_by_extension(ext)
        .unwrap_or_else(|| ss.find_syntax_plain_text());

    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut job = LayoutJob::default();
    let font_id = FontId::monospace(12.5);

    // Highlight up to first 600 lines for instant 60 FPS preview rendering
    for line in code.lines().take(600) {
        let with_nl = format!("{line}\n");
        if let Ok(ranges) = highlighter.highlight_line(&with_nl, ss) {
            for (style, text) in ranges {
                let Style { foreground, .. } = style;
                let color = Color32::from_rgb(foreground.r, foreground.g, foreground.b);
                job.append(
                    text,
                    0.0,
                    TextFormat {
                        font_id: font_id.clone(),
                        color,
                        ..Default::default()
                    },
                );
            }
        } else {
            job.append(
                &with_nl,
                0.0,
                TextFormat {
                    font_id: font_id.clone(),
                    ..Default::default()
                },
            );
        }
    }

    if code.lines().count() > 600 {
        job.append(
            "\n... (更多行已折叠以保持 60 FPS 极速预览) ...",
            0.0,
            TextFormat {
                font_id,
                color: Color32::GRAY,
                ..Default::default()
            },
        );
    }

    job
}

fn render_simple_markdown(ui: &mut Ui, content: &str) {
    let mut in_code_block = false;
    for line in content.lines().take(800) {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            ui.separator();
            continue;
        }
        if in_code_block {
            ui.label(egui::RichText::new(line).monospace().size(12.5));
        } else if let Some(h1) = trimmed.strip_prefix("# ") {
            ui.heading(h1);
        } else if let Some(h2) = trimmed.strip_prefix("## ") {
            ui.label(egui::RichText::new(h2).strong().size(17.0));
        } else if let Some(h3) = trimmed.strip_prefix("### ") {
            ui.label(egui::RichText::new(h3).strong().size(14.5));
        } else if let Some(bullet) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            ui.label(format!("• {bullet}"));
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            ui.colored_label(Color32::from_rgb(130, 175, 220), format!("│ {quote}"));
        } else {
            ui.label(line);
        }
    }
}
