use super::highlight::{
    detect_preview_language, highlight_code_to_layout_job, PREVIEW_HL_MAX_CHARS,
};
use super::text::{
    decode_best_effort_text, hex_dump_string, is_likely_utf8_text, is_text_preview_ext,
    HEX_PREVIEW_BYTES,
};
use egui::text::LayoutJob;
use egui::{ColorImage, Context, TextStyle, TextureHandle};

/// Maximum preview size loaded into memory (4 MiB).
pub const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

/// View mode in the preview modal (mirrors Standard's mode bar).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PreviewMode {
    Rendered,
    Source,
    Highlight,
    Plain,
    /// Raster/vector image rendering (PNG, JPG, SVG, ...).
    Image,
    /// Manual Hex + ASCII view for any text/image/binary entry.
    Hex,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PreviewKind {
    Markdown,
    Code,
    Text,
    Image,
    Binary,
    None,
}

/// Prepared preview content ready for rendering.
pub enum PreviewContent {
    Text {
        filename: String,
        lang: String,
        content: String,
        is_markdown: bool,
        truncated: bool,
        highlighted: Option<LayoutJob>,
    },
    Image {
        filename: String,
        texture: TextureHandle,
        /// First `HEX_PREVIEW_BYTES` raw bytes, kept for the Hex view.
        raw_prefix: Vec<u8>,
        truncated: bool,
    },
    BinaryHex {
        filename: String,
        hex_dump: String,
        /// Bytes actually covered by `hex_dump`.
        dump_bytes: usize,
        /// Best-effort text for text-capable formats that are not clean UTF-8.
        text: Option<String>,
        truncated: bool,
    },
    Error(String),
}

impl PreviewContent {
    pub(super) fn filename(&self) -> Option<&str> {
        match self {
            PreviewContent::Text { filename, .. }
            | PreviewContent::Image { filename, .. }
            | PreviewContent::BinaryHex { filename, .. } => Some(filename),
            PreviewContent::Error(_) => None,
        }
    }
}

pub(super) fn preview_mono_size(ctx: &Context) -> f32 {
    ctx.style()
        .text_styles
        .get(&TextStyle::Monospace)
        .map(|f| f.size)
        .unwrap_or(12.0)
}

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

    // 1. Image formats (PNG, JPG, WebP, GIF, BMP, ICO, SVG)
    if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg"
    ) {
        let color_img = if ext == "svg" {
            egui_extras::image::load_svg_bytes(raw).ok()
        } else {
            image::load_from_memory(raw).ok().map(|img| {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
            })
        };
        if let Some(color_img) = color_img {
            let tex = ctx.load_texture(
                format!("preview_{entry_path}"),
                color_img,
                egui::TextureOptions::LINEAR,
            );
            return PreviewContent::Image {
                filename: entry_path.to_string(),
                texture: tex,
                raw_prefix: raw[..raw.len().min(HEX_PREVIEW_BYTES)].to_vec(),
                truncated: full_entry_size > raw.len() as u64,
            };
        }
    }

    // 2. Text / Code / JSON / Markdown (UTF-8 probe, same as Standard backend)
    if is_likely_utf8_text(raw) {
        let mut text = String::from_utf8_lossy(raw).into_owned();
        // Pretty-format JSON for readability
        if ext == "json" {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                    text = pretty;
                }
            }
        }
        let lang = detect_preview_language(entry_path);
        let is_markdown = lang == "markdown";
        let is_code = !is_markdown && lang != "plain";
        let dark = ctx.style().visuals.dark_mode;
        let base_color = ctx.style().visuals.text_color();
        let mono_size = preview_mono_size(ctx);
        let highlighted = if is_code && text.chars().count() <= PREVIEW_HL_MAX_CHARS {
            Some(highlight_code_to_layout_job(
                &text, &lang, dark, base_color, mono_size,
            ))
        } else {
            None
        };
        return PreviewContent::Text {
            filename: entry_path.to_string(),
            lang,
            content: text,
            is_markdown,
            truncated: full_entry_size > raw.len() as u64,
            highlighted,
        };
    }

    // 3. Text-capable formats whose bytes are not clean UTF-8 (binary/UTF-16 configs, legacy
    //    code pages): keep a text view as the default instead of dropping straight into Hex.
    if is_text_preview_ext(entry_path) {
        let text = decode_best_effort_text(raw);
        if !text.trim().is_empty() {
            let dump_len = raw.len().min(HEX_PREVIEW_BYTES);
            return PreviewContent::BinaryHex {
                filename: entry_path.to_string(),
                hex_dump: hex_dump_string(raw, HEX_PREVIEW_BYTES),
                dump_bytes: dump_len,
                text: Some(text),
                truncated: full_entry_size > dump_len as u64,
            };
        }
    }

    // 4. Binary Hex + ASCII fallback (first 8 KiB)
    let dump_len = raw.len().min(HEX_PREVIEW_BYTES);
    let hex_dump = hex_dump_string(raw, HEX_PREVIEW_BYTES);

    PreviewContent::BinaryHex {
        filename: entry_path.to_string(),
        hex_dump,
        dump_bytes: dump_len,
        text: None,
        truncated: full_entry_size > dump_len as u64,
    }
}
