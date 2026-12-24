//! Built-in lightweight instant previewer (PRD Section 4.4.2):
//! - Centered modal layout & interactions
//! - Syntax-highlighted source code & text (with Highlighted / Plain toggle), JSON pretty-print
//! - Rich Markdown viewer (with Rendered / Source toggle)
//! - Image viewer (PNG, JPG, WebP, GIF, BMP, ICO) & SVG
//! - Hex + ASCII fallback viewer for binary files
//! - Async loading, size overflow fallback and 4 MiB truncation notes

use crate::app::HyperZipApp;
use crate::ui::i18n::{tr, Msg};
use crate::ui::theme::{self, Palette};
use egui::text::LayoutJob;
use egui::{
    Color32, ColorImage, Context, CornerRadius, FontFamily, FontId, Frame, Label, Margin,
    RichText, ScrollArea, Sense, Stroke, TextFormat, TextureHandle, TextStyle, TextWrapMode, Ui,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme_set() -> &'static ThemeSet {
    THEME_SET.get_or_init(ThemeSet::load_defaults)
}

/// Maximum preview size loaded into memory (4 MiB).
pub const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;
const HEX_PREVIEW_BYTES: usize = 8 * 1024;
const PREVIEW_HL_MAX_CHARS: usize = 300_000;
const PREVIEW_MD_MAX_CHARS: usize = 512_000;

/// View mode in the preview modal (mirrors Standard's mode bar).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PreviewMode {
    Rendered,
    Source,
    Highlight,
    Plain,
    /// Manual Hex + ASCII view for any text/binary entry.
    Hex,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewKind {
    Markdown,
    Code,
    Text,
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
        truncated: bool,
    },
    BinaryHex {
        filename: String,
        hex_dump: String,
        truncated: bool,
    },
    Error(String),
}

impl PreviewContent {
    fn filename(&self) -> Option<&str> {
        match self {
            PreviewContent::Text { filename, .. }
            | PreviewContent::Image { filename, .. }
            | PreviewContent::BinaryHex { filename, .. } => Some(filename),
            PreviewContent::Error(_) => None,
        }
    }
}

fn preview_mono_size(ctx: &Context) -> f32 {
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
                &text,
                &lang,
                dark,
                base_color,
                mono_size,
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

    // 3. Binary Hex + ASCII fallback (first 8 KiB)
    let dump_len = raw.len().min(HEX_PREVIEW_BYTES);
    let hex_dump = hex_dump_string(raw, HEX_PREVIEW_BYTES);

    PreviewContent::BinaryHex {
        filename: entry_path.to_string(),
        hex_dump,
        truncated: full_entry_size > dump_len as u64,
    }
}

/// Render a classic `offset  hex bytes  |ascii|` dump for at most `limit` bytes.
fn hex_dump_string(bytes: &[u8], limit: usize) -> String {
    let dump_len = bytes.len().min(limit);
    let mut hex_dump = String::with_capacity(dump_len * 4);
    for (row, chunk) in bytes[..dump_len].chunks(16).enumerate() {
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
    hex_dump
}

fn is_likely_utf8_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let probe = &bytes[..bytes.len().min(2048)];
    !probe.contains(&0) && std::str::from_utf8(probe).is_ok()
}

fn lang_alias(key: &str) -> Option<&'static str> {
    match key {
        "js" | "mjs" | "cjs" | "jsx" | "javascript" => Some("js"),
        "ts" | "tsx" | "typescript" => Some("ts"),
        "json" | "jsonc" => Some("json"),
        "html" | "htm" | "xml" | "svg" | "xaml" | "plist" => Some("markup"),
        "css" | "scss" | "less" => Some("css"),
        "rs" | "rust" => Some("rust"),
        "py" | "pyw" | "python" => Some("python"),
        "c" | "h" => Some("c"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "c++" => Some("cpp"),
        "cs" | "c#" | "csharp" => Some("csharp"),
        "java" => Some("java"),
        "kt" | "kts" | "kotlin" => Some("kotlin"),
        "go" | "golang" => Some("go"),
        "rb" | "ruby" => Some("ruby"),
        "php" => Some("php"),
        "lua" => Some("lua"),
        "swift" => Some("swift"),
        "zig" => Some("zig"),
        "sql" => Some("sql"),
        "sh" | "bash" | "zsh" | "shell" => Some("shell"),
        "ps1" | "psm1" | "powershell" => Some("powershell"),
        "bat" | "cmd" => Some("bat"),
        "toml" => Some("toml"),
        "yaml" | "yml" => Some("yaml"),
        "ini" | "cfg" | "conf" | "properties" => Some("ini"),
        _ => None,
    }
}

fn detect_preview_language(path: &str) -> String {
    let lower = path.trim().to_lowercase();
    if let Some(direct) = lang_alias(&lower) {
        return direct.to_string();
    }
    let base = lower.rsplit(['\\', '/']).next().unwrap_or("");
    let ext = base.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if matches!(ext, "md" | "markdown" | "mdx") {
        return "markdown".to_string();
    }
    if base == "dockerfile" || base.starts_with("dockerfile.") {
        return "docker".to_string();
    }
    if base == "makefile" || base == "gnumakefile" {
        return "shell".to_string();
    }
    if let Some(lang) = lang_alias(ext) {
        return lang.to_string();
    }
    "plain".to_string()
}

fn normalize_code_lang(raw: &str) -> String {
    let key = raw.trim().to_lowercase();
    match key.as_str() {
        "" => "plain".to_string(),
        "dockerfile" => "docker".to_string(),
        "makefile" | "gnumakefile" => "shell".to_string(),
        _ => lang_alias(&key).unwrap_or(&key).to_string(),
    }
}

fn syntax_for_lang<'a>(ss: &'a SyntaxSet, lang: &str) -> &'a SyntaxReference {
    let candidates: &[&str] = match lang {
        "js" => &["js"],
        "ts" => &["ts", "js"],
        "json" => &["json"],
        "markup" => &["html"],
        "css" => &["css"],
        "rust" => &["rs"],
        "python" => &["py"],
        "c" => &["c"],
        "cpp" => &["cpp"],
        "csharp" => &["cs"],
        "java" => &["java"],
        "kotlin" => &["kt", "java"],
        "go" => &["go"],
        "ruby" => &["rb"],
        "php" => &["php"],
        "lua" => &["lua"],
        "swift" => &["swift", "java"],
        "zig" => &["zig", "rs"],
        "sql" => &["sql"],
        "shell" => &["sh"],
        "powershell" => &["ps1"],
        "bat" => &["bat"],
        "toml" => &["toml", "ini"],
        "yaml" => &["yaml"],
        "ini" => &["ini"],
        "docker" => &["Dockerfile", "sh"],
        "markdown" => &["md"],
        _ => &["txt"],
    };
    for cand in candidates {
        if let Some(s) = ss.find_syntax_by_token(cand) {
            return s;
        }
        if let Some(s) = ss.find_syntax_by_extension(cand) {
            return s;
        }
    }
    ss.find_syntax_plain_text()
}

/// Map base16-ocean colors to Standard's VSCode-like token palette.
fn map_syntect_color(fg: (u8, u8, u8), dark: bool) -> Option<(Color32, bool)> {
    let rgb = Color32::from_rgb;
    match fg {
        (0x65, 0x73, 0x7e) if dark => Some((
            if dark { rgb(0x6a, 0x99, 0x55) } else { rgb(0x00, 0x80, 0x00) },
            true,
        )),
        (0xa7, 0xad, 0xba) if !dark => Some((rgb(0x00, 0x80, 0x00), true)),
        (0xa3, 0xbe, 0x8c) => Some((
            if dark { rgb(0xce, 0x91, 0x78) } else { rgb(0xa3, 0x15, 0x15) },
            false,
        )),
        (0xd0, 0x87, 0x70) => Some((
            if dark { rgb(0xb5, 0xce, 0xa8) } else { rgb(0x09, 0x86, 0x58) },
            false,
        )),
        (0xb4, 0x8e, 0xad) => Some((
            if dark { rgb(0x56, 0x9c, 0xd6) } else { rgb(0x00, 0x00, 0xff) },
            false,
        )),
        (0x8f, 0xa1, 0xb3) => Some((
            if dark { rgb(0xdc, 0xdc, 0xaa) } else { rgb(0x79, 0x5e, 0x26) },
            false,
        )),
        (0xbf, 0x61, 0x6a) => Some((
            if dark { rgb(0x9c, 0xdc, 0xfe) } else { rgb(0x04, 0x51, 0xa5) },
            false,
        )),
        (0xeb, 0xcb, 0x8b) => Some((
            if dark { rgb(0x56, 0x9c, 0xd6) } else { rgb(0x00, 0x00, 0xff) },
            false,
        )),
        (0x96, 0xb5, 0xb4) => Some((
            if dark { rgb(0x9c, 0xdc, 0xfe) } else { rgb(0x04, 0x51, 0xa5) },
            false,
        )),
        _ => None,
    }
}

fn highlight_code_to_layout_job(
    code: &str,
    lang: &str,
    dark: bool,
    base_color: Color32,
    font_size: f32,
) -> LayoutJob {
    let normalized = normalize_code_lang(lang);
    let display_code = code.replace('\t', "    ");
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let font_id = FontId::new(font_size, FontFamily::Monospace);
    let line_height = Some(font_size * 1.55);

    if normalized == "plain" || normalized == "text" {
        job.append(
            &display_code,
            0.0,
            TextFormat {
                font_id,
                color: base_color,
                line_height,
                ..Default::default()
            },
        );
        return job;
    }

    let ss = syntax_set();
    let ts = theme_set();
    let theme_name = if dark {
        "base16-ocean.dark"
    } else {
        "base16-ocean.light"
    };
    let theme = &ts.themes[theme_name];
    let syntax = syntax_for_lang(ss, &normalized);
    let mut highlighter = HighlightLines::new(syntax, theme);

    for line in display_code.split_inclusive('\n') {
        match highlighter.highlight_line(line, ss) {
            Ok(ranges) => {
                for (style, text) in ranges {
                    let fg = (style.foreground.r, style.foreground.g, style.foreground.b);
                    let (color, mapped_italic) = map_syntect_color(fg, dark).unwrap_or((base_color, false));
                    let italic = mapped_italic || style.font_style.contains(FontStyle::ITALIC);
                    job.append(
                        text,
                        0.0,
                        TextFormat {
                            font_id: font_id.clone(),
                            color,
                            italics: italic,
                            line_height,
                            ..Default::default()
                        },
                    );
                }
            }
            Err(_) => {
                job.append(
                    line,
                    0.0,
                    TextFormat {
                        font_id: font_id.clone(),
                        color: base_color,
                        line_height,
                        ..Default::default()
                    },
                );
            }
        }
    }
    job
}

fn cached_highlight_job(
    ui: &Ui,
    code: &str,
    lang: &str,
    pal: &Palette,
    font_size: f32,
) -> LayoutJob {
    let mut hasher = DefaultHasher::new();
    code.hash(&mut hasher);
    lang.hash(&mut hasher);
    pal.dark.hash(&mut hasher);
    pal.text.r().hash(&mut hasher);
    pal.text.g().hash(&mut hasher);
    pal.text.b().hash(&mut hasher);
    font_size.to_bits().hash(&mut hasher);
    let id = egui::Id::new(("hz_preview_md_code", hasher.finish()));
    let ctx = ui.ctx();
    if let Some(job) = ctx.data(|d| d.get_temp::<LayoutJob>(id)) {
        return job;
    }
    let job = highlight_code_to_layout_job(code, lang, pal.dark, pal.text, font_size);
    ctx.data_mut(|d| d.insert_temp(id, job.clone()));
    job
}

// ===========================================================================
// Markdown renderer (mirrors Standard's hz-markdown renderer)
// ===========================================================================

#[derive(Clone, Copy, Default)]
struct InlineFlags {
    code: bool,
    bold: bool,
    italic: bool,
    strike: bool,
    link: bool,
    blocked: bool,
    image: bool,
}

struct InlineSpan {
    text: String,
    flags: InlineFlags,
}

fn push_span(out: &mut Vec<InlineSpan>, text: String, flags: InlineFlags) {
    if !text.is_empty() {
        out.push(InlineSpan { text, flags });
    }
}

fn sanitize_md_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || url.starts_with('#')
    {
        Some(url.to_string())
    } else {
        None
    }
}

fn parse_inline(text: &str, flags: InlineFlags, depth: u8, out: &mut Vec<InlineSpan>) {
    if depth > 8 {
        push_span(out, text.to_string(), flags);
        return;
    }
    let mut plain = String::new();
    let mut i = 0usize;
    while i < text.len() {
        let b = text.as_bytes()[i];

        // `code`
        if b == b'`' {
            let run = text[i..].bytes().take_while(|b| *b == b'`').count();
            let delim = &text[i..i + run];
            if let Some(rel) = text[i + run..].find(delim) {
                let content = &text[i + run..i + run + rel];
                if !content.contains('`') && !content.contains('\n') {
                    push_span(out, std::mem::take(&mut plain), flags);
                    let mut code = content;
                    if code.len() >= 2
                        && code.starts_with(' ')
                        && code.ends_with(' ')
                        && !code.trim().is_empty()
                    {
                        code = &code[1..code.len() - 1];
                    }
                    let mut f = flags;
                    f.code = true;
                    push_span(out, code.to_string(), f);
                    i += run + rel + run;
                    continue;
                }
            }
            for _ in 0..run {
                plain.push('`');
            }
            i += run;
            continue;
        }

        // ![alt](url) or [label](url)
        if (b == b'!' && text[i + 1..].starts_with('[')) || b == b'[' {
            let is_image = b == b'!';
            let bracket_start = if is_image { i + 2 } else { i + 1 };
            let mut parsed = false;
            if let Some(label_rel) = text[bracket_start..].find(']') {
                let label = &text[bracket_start..bracket_start + label_rel];
                let after_bracket = bracket_start + label_rel + 1;
                if text[after_bracket..].starts_with('(') {
                    let paren_start = after_bracket + 1;
                    let line_end = text[paren_start..]
                        .find('\n')
                        .map(|r| paren_start + r)
                        .unwrap_or(text.len());
                    if let Some(close_rel) = text[paren_start..line_end].find(')') {
                        let inner = &text[paren_start..paren_start + close_rel];
                        let mut split = inner.splitn(2, |c: char| c.is_whitespace());
                        let url = split.next().unwrap_or("");
                        let rest = split.next().unwrap_or("").trim();
                        let title_ok = rest.is_empty()
                            || (rest.len() >= 2
                                && ((rest.starts_with('"') && rest.ends_with('"'))
                                    || (rest.starts_with('\'') && rest.ends_with('\''))));
                        let label_ok = is_image || !label.is_empty();
                        if !url.is_empty() && title_ok && label_ok {
                            push_span(out, std::mem::take(&mut plain), flags);
                            if is_image {
                                let alt = if label.is_empty() { "image" } else { label };
                                let mut f = flags;
                                f.image = true;
                                push_span(out, alt.to_string(), f);
                            } else {
                                let valid = sanitize_md_url(url).is_some();
                                let mut f = flags;
                                if valid {
                                    f.link = true;
                                } else {
                                    f.blocked = true;
                                }
                                parse_inline(label, f, depth + 1, out);
                            }
                            i = paren_start + close_rel + 1;
                            parsed = true;
                        }
                    }
                }
            }
            if parsed {
                continue;
            }
            plain.push(b as char);
            i += 1;
            continue;
        }

        // <autolink>
        if b == b'<' {
            if let Some(close_rel) = text[i + 1..].find('>') {
                let inner = &text[i + 1..i + 1 + close_rel];
                let lower = inner.to_ascii_lowercase();
                if !inner.chars().any(char::is_whitespace)
                    && (lower.starts_with("http://")
                        || lower.starts_with("https://")
                        || lower.starts_with("mailto:"))
                {
                    push_span(out, std::mem::take(&mut plain), flags);
                    let mut f = flags;
                    f.link = true;
                    push_span(out, inner.to_string(), f);
                    i = i + 1 + close_rel + 1;
                    continue;
                }
            }
            plain.push('<');
            i += 1;
            continue;
        }

        // **bold** / __bold__
        if text[i..].starts_with("**") || text[i..].starts_with("__") {
            let delim = &text[i..i + 2];
            if let Some(rel) = text[i + 2..].find(delim) {
                push_span(out, std::mem::take(&mut plain), flags);
                let mut f = flags;
                f.bold = true;
                parse_inline(&text[i + 2..i + 2 + rel], f, depth + 1, out);
                i += 2 + rel + 2;
                continue;
            }
            plain.push(b as char);
            i += 1;
            continue;
        }

        // ~~strike~~
        if text[i..].starts_with("~~") {
            if let Some(rel) = text[i + 2..].find("~~") {
                push_span(out, std::mem::take(&mut plain), flags);
                let mut f = flags;
                f.strike = true;
                parse_inline(&text[i + 2..i + 2 + rel], f, depth + 1, out);
                i += 2 + rel + 2;
                continue;
            }
            plain.push('~');
            i += 1;
            continue;
        }

        // *italic*
        if b == b'*' {
            if let Some(rel) = text[i + 1..].find('*') {
                let content = &text[i + 1..i + 1 + rel];
                if !content.is_empty() && !content.contains('\n') && !content.contains('*') {
                    push_span(out, std::mem::take(&mut plain), flags);
                    let mut f = flags;
                    f.italic = true;
                    parse_inline(content, f, depth + 1, out);
                    i += 1 + rel + 1;
                    continue;
                }
            }
            plain.push('*');
            i += 1;
            continue;
        }

        let ch = text[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }
    push_span(out, plain, flags);
}

fn md_inline_job(
    _ui: &Ui,
    pal: &Palette,
    text: &str,
    base_size: f32,
    base_color: Color32,
    max_width: f32,
    line_height: f32,
) -> LayoutJob {
    let mut spans = Vec::new();
    parse_inline(text, InlineFlags::default(), 0, &mut spans);
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width.max(20.0);
    for span in spans {
        let f = span.flags;
        let size = if f.bold { base_size + 0.5 } else { base_size };
        let font_id = if f.code {
            FontId::new(base_size * 0.92, FontFamily::Monospace)
        } else {
            FontId::new(size, FontFamily::Proportional)
        };
        let color = if f.code {
            base_color
        } else if f.link {
            pal.accent
        } else if f.blocked || f.image {
            pal.text_muted
        } else {
            base_color
        };
        let mut fmt = TextFormat {
            font_id,
            color,
            italics: f.italic || f.image,
            line_height: Some(line_height),
            ..Default::default()
        };
        if f.code {
            fmt.background = theme::with_alpha(pal.text, 0.10);
        } else if f.image {
            fmt.background = pal.faint;
        }
        if f.link {
            fmt.underline = Stroke::new(1.0_f32, pal.accent);
        }
        if f.strike || f.blocked {
            fmt.strikethrough = Stroke::new(1.0_f32, pal.text_muted);
        }
        job.append(&span.text, 0.0, fmt);
    }
    job
}

fn leading_ws_len(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ' || *b == b'\t').count()
}

fn parse_fence(line: &str) -> Option<(char, usize, &str)> {
    let s = line.trim_start();
    let marker = s.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let run = s.chars().take_while(|&c| c == marker).count();
    if run < 3 {
        return None;
    }
    let rest = s[run..].trim();
    if rest.is_empty()
        || rest
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '#' | '-'))
    {
        Some((marker, run, rest))
    } else {
        None
    }
}

fn is_fence_start(line: &str) -> bool {
    let s = line.trim_start();
    let Some(c) = s.chars().next() else {
        return false;
    };
    if c != '`' && c != '~' {
        return false;
    }
    s.chars().take_while(|&ch| ch == c).count() >= 3
}

fn parse_heading(line: &str) -> Option<(usize, &str)> {
    let leading = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    if leading > 3 {
        return None;
    }
    let s = &line[leading..];
    let hashes = s.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = &s[hashes..];
    if after.is_empty() || !after.chars().next().is_some_and(|c| c.is_whitespace()) {
        return None;
    }
    let content = after.trim().trim_end_matches('#').trim_end();
    Some((hashes, content))
}

fn is_hr(line: &str) -> bool {
    let leading = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    if leading > 3 {
        return false;
    }
    let s = &line[leading..];
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 1;
    for c in chars {
        if c == first {
            count += 1;
        } else if !c.is_whitespace() {
            return false;
        }
    }
    count >= 3
}

fn strip_blockquote(line: &str) -> Option<&str> {
    let leading = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    if leading > 3 {
        return None;
    }
    let s = &line[leading..];
    let rest = s.strip_prefix('>')?;
    if let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            return Some(&rest[c.len_utf8()..]);
        }
    }
    Some(rest)
}

fn split_table_row(line: &str) -> Vec<String> {
    let mut s = line.trim();
    if let Some(r) = s.strip_prefix('|') {
        s = r;
    }
    if let Some(r) = s.strip_suffix('|') {
        s = r;
    }
    s.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_table_separator(line: &str) -> bool {
    let cells = split_table_row(line);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|c| {
        let mut core = c.trim();
        if let Some(r) = core.strip_prefix(':') {
            core = r;
        }
        if let Some(r) = core.strip_suffix(':') {
            core = r;
        }
        core.len() >= 3 && core.chars().all(|ch| ch == '-')
    })
}

struct MdListLine<'a> {
    indent: usize,
    ordered: bool,
    content: &'a str,
}

fn parse_list_line(line: &str) -> Option<MdListLine<'_>> {
    let indent = leading_ws_len(line);
    let rest = &line[indent..];
    let first = rest.chars().next()?;
    let marker_end;
    let ordered;
    if matches!(first, '-' | '*' | '+') {
        marker_end = first.len_utf8();
        ordered = false;
    } else if first.is_ascii_digit() {
        let mut idx = 0;
        for (i, c) in rest.char_indices() {
            if c.is_ascii_digit() {
                idx = i + c.len_utf8();
            } else {
                break;
            }
        }
        let next = rest[idx..].chars().next()?;
        if next != '.' && next != ')' {
            return None;
        }
        marker_end = idx + next.len_utf8();
        ordered = true;
    } else {
        return None;
    }
    let after = &rest[marker_end..];
    if after.is_empty() || !after.chars().next().is_some_and(|c| c.is_whitespace()) {
        return None;
    }
    let content = after.trim_start();
    Some(MdListLine {
        indent,
        ordered,
        content,
    })
}

fn md_body_size(ui: &Ui) -> f32 {
    ui.style()
        .text_styles
        .get(&TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(13.5)
}

fn draw_md_divider(ui: &mut Ui, pal: &Palette) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0), 1.0),
        Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0.0, pal.border);
}

fn render_md_table_cell(
    ui: &mut Ui,
    pal: &Palette,
    text: &str,
    header: bool,
    size: f32,
    muted: bool,
) {
    let fill = if header {
        theme::with_alpha(pal.text, 0.07)
    } else {
        Color32::TRANSPARENT
    };
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .inner_margin(Margin::symmetric(10, 5))
        .show(ui, |ui| {
            let color = if header || !muted {
                pal.text
            } else {
                pal.text_muted
            };
            let job = md_inline_job(ui, pal, text, size, color, f32::INFINITY, size * 1.4);
            ui.add(
                Label::new(job)
                    .wrap_mode(TextWrapMode::Extend)
                    .selectable(true),
            );
        });
}

fn render_md_blocks(
    ui: &mut Ui,
    pal: &Palette,
    lines: &[&str],
    depth: u8,
    muted: bool,
    body_size: f32,
    id_counter: &mut usize,
) {
    let base_color = if muted { pal.text_muted } else { pal.text };
    if depth > 8 {
        let joined = lines.join("\n");
        let job = md_inline_job(
            ui,
            pal,
            &joined,
            body_size,
            base_color,
            ui.available_width(),
            body_size * 1.65,
        );
        ui.add(Label::new(job).wrap().selectable(true));
        return;
    }

    let mut i = 0usize;
    let mut first_block = true;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if let Some((marker, min_len, info)) = parse_fence(line) {
            if !first_block {
                ui.add_space(10.0);
            }
            first_block = false;
            let mut code_lines: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() {
                if let Some((cm, cl, ci)) = parse_fence(lines[i]) {
                    if cm == marker && cl >= min_len && ci.is_empty() {
                        i += 1;
                        break;
                    }
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            let code = code_lines.join("\n");
            let lang_label = info.trim();
            let mono_size = ui
                .style()
                .text_styles
                .get(&TextStyle::Monospace)
                .map(|f| f.size)
                .unwrap_or(12.0);
            let lang_key = if lang_label.is_empty() {
                "plain".to_string()
            } else {
                normalize_code_lang(lang_label)
            };
            let job = cached_highlight_job(ui, &code, &lang_key, pal, mono_size);
            Frame::NONE
                .fill(theme::with_alpha(pal.surface, 0.55))
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(pal.radius))
                .inner_margin(Margin::same(0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !lang_label.is_empty() {
                        Frame::NONE
                            .inner_margin(Margin::symmetric(10, 3))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(lang_label.to_uppercase())
                                        .size(10.5)
                                        .color(pal.text_muted),
                                );
                            });
                        draw_md_divider(ui, pal);
                    }
                    Frame::NONE
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            *id_counter += 1;
                            ScrollArea::horizontal()
                                .id_salt(("hz_md_code_scroll", *id_counter))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(job)
                                            .wrap_mode(TextWrapMode::Extend)
                                            .selectable(true),
                                    );
                                });
                        });
                });
            continue;
        }

        // Heading
        if let Some((level, text)) = parse_heading(line) {
            if !first_block {
                ui.add_space(10.0);
            }
            first_block = false;
            let scale = match level {
                1 => 1.55,
                2 => 1.32,
                3 => 1.16,
                4 => 1.04,
                _ => 0.96,
            };
            let hsize = body_size * scale;
            let hcolor = if level >= 5 || muted {
                pal.text_muted
            } else {
                pal.text
            };
            let job = md_inline_job(
                ui,
                pal,
                text,
                hsize,
                hcolor,
                ui.available_width(),
                hsize * 1.3,
            );
            ui.add(Label::new(job).wrap().selectable(true));
            if level <= 2 {
                ui.add_space(2.0);
                draw_md_divider(ui, pal);
            }
            i += 1;
            continue;
        }

        // Horizontal rule
        if is_hr(line) {
            if !first_block {
                ui.add_space(8.0);
            }
            first_block = false;
            draw_md_divider(ui, pal);
            i += 1;
            continue;
        }

        // Blockquote
        if strip_blockquote(line).is_some() {
            if !first_block {
                ui.add_space(10.0);
            }
            first_block = false;
            let mut inner: Vec<&str> = Vec::new();
            while i < lines.len() {
                if let Some(stripped) = strip_blockquote(lines[i]) {
                    inner.push(stripped);
                    i += 1;
                } else {
                    break;
                }
            }
            let top = ui.cursor().top();
            let left = ui.cursor().left();
            let resp = ui.horizontal_top(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    render_md_blocks(ui, pal, &inner, depth + 1, true, body_size, id_counter);
                });
            });
            let bottom = resp.response.rect.bottom().max(top + 6.0);
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(left, top),
                    egui::pos2(left + 3.0, bottom),
                ),
                1.5,
                theme::with_alpha(pal.accent, 0.55),
            );
            continue;
        }

        // Table
        if line.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]) {
            if !first_block {
                ui.add_space(10.0);
            }
            first_block = false;
            let header = split_table_row(line);
            i += 2;
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() && lines[i].contains('|') {
                rows.push(split_table_row(lines[i]));
                i += 1;
            }
            let table_size = (body_size - 1.0).max(12.0);
            *id_counter += 1;
            let counter = *id_counter;
            ScrollArea::horizontal()
                .id_salt(("hz_md_table_scroll", counter))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new(("hz_md_table_grid", counter))
                        .num_columns(header.len().max(1))
                        .spacing(egui::vec2(0.0, 0.0))
                        .show(ui, |ui| {
                            for cell in &header {
                                render_md_table_cell(ui, pal, cell, true, table_size, muted);
                            }
                            ui.end_row();
                            for row in &rows {
                                for c in 0..header.len() {
                                    let text = row.get(c).map(String::as_str).unwrap_or("");
                                    render_md_table_cell(ui, pal, text, false, table_size, muted);
                                }
                                ui.end_row();
                            }
                        });
                });
            continue;
        }

        // List
        if let Some(first_item) = parse_list_line(line) {
            if !first_block {
                ui.add_space(8.0);
            }
            first_block = false;
            let base_indent = first_item.indent;
            let ordered = first_item.ordered;
            let mut item_index = 0usize;
            let marker_color = base_color;
            while i < lines.len() {
                let Some(lm) = parse_list_line(lines[i]) else {
                    break;
                };
                if lm.indent != base_indent {
                    break;
                }
                let content = lm.content.to_string();
                i += 1;
                let mut sublines: Vec<&str> = Vec::new();
                while i < lines.len() {
                    let next = lines[i];
                    if next.trim().is_empty() {
                        let mut j = i + 1;
                        while j < lines.len() && lines[j].trim().is_empty() {
                            j += 1;
                        }
                        if j < lines.len() && leading_ws_len(lines[j]) > base_indent {
                            sublines.push("");
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    let indent_next = leading_ws_len(next);
                    if indent_next > base_indent {
                        let cut = indent_next.min(base_indent + 2);
                        sublines.push(&next[cut..]);
                        i += 1;
                        continue;
                    }
                    break;
                }
                item_index += 1;
                let marker = if ordered {
                    format!("{item_index}.")
                } else {
                    match depth % 3 {
                        0 => "•".to_string(),
                        1 => "◦".to_string(),
                        _ => "▪".to_string(),
                    }
                };
                let row_w = ui.available_width();
                ui.horizontal_top(|ui| {
                    ui.add_space(18.0);
                    ui.label(RichText::new(&marker).size(body_size).color(marker_color));
                    let job = md_inline_job(
                        ui,
                        pal,
                        &content,
                        body_size,
                        base_color,
                        (ui.available_width()).max(40.0),
                        body_size * 1.65,
                    );
                    ui.add(Label::new(job).wrap().selectable(true));
                });
                let _ = row_w;
                if !sublines.is_empty() {
                    let has_nested_list = sublines.iter().any(|l| parse_list_line(l).is_some());
                    ui.horizontal_top(|ui| {
                        ui.add_space(32.0);
                        ui.vertical(|ui| {
                            if has_nested_list {
                                render_md_blocks(
                                    ui,
                                    pal,
                                    &sublines,
                                    depth + 1,
                                    muted,
                                    body_size,
                                    id_counter,
                                );
                            } else {
                                for line in &sublines {
                                    if line.trim().is_empty() {
                                        ui.add_space(body_size * 0.5);
                                        continue;
                                    }
                                    let job = md_inline_job(
                                        ui,
                                        pal,
                                        line,
                                        body_size,
                                        base_color,
                                        ui.available_width(),
                                        body_size * 1.65,
                                    );
                                    ui.add(Label::new(job).wrap().selectable(true));
                                }
                            }
                        });
                    });
                }
                ui.add_space(2.5);
            }
            continue;
        }

        // Paragraph
        if !first_block {
            ui.add_space(8.0);
        }
        first_block = false;
        let mut para_lines: Vec<&str> = vec![line];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            if next.trim().is_empty() {
                break;
            }
            if is_fence_start(next) {
                break;
            }
            if parse_heading(next).is_some() {
                break;
            }
            if strip_blockquote(next).is_some() {
                break;
            }
            if parse_list_line(next).is_some() {
                break;
            }
            if is_hr(next) {
                break;
            }
            if next.contains('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]) {
                break;
            }
            para_lines.push(next);
            i += 1;
        }
        let joined = para_lines.join("\n");
        let job = md_inline_job(
            ui,
            pal,
            &joined,
            body_size,
            base_color,
            ui.available_width(),
            body_size * 1.65,
        );
        ui.add(Label::new(job).wrap().selectable(true));
    }
}

fn render_markdown(ui: &mut Ui, pal: &Palette, content: &str) {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let body_size = md_body_size(ui);
    let mut id_counter = 0usize;
    render_md_blocks(ui, pal, &lines, 0, false, body_size, &mut id_counter);
}

// ===========================================================================
// Preview body renderers
// ===========================================================================

fn render_preview_note(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.add(
        Label::new(RichText::new(text).size(11.5).color(pal.text_muted)).selectable(true),
    );
}

fn mono_job(text: &str, size: f32, color: Color32, line_height: f32, wrap_width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: FontId::new(size, FontFamily::Monospace),
            color,
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    job
}

#[allow(clippy::too_many_arguments)]
fn render_preview_body(
    ui: &mut Ui,
    preview: &PreviewContent,
    pal: &Palette,
    lang: hyperzip_core::config::Language,
    kind: PreviewKind,
    active_mode: PreviewMode,
    overflowed: bool,
    screen_h: f32,
    body_max_h: f32,
    inner_w: f32,
    inner_min_h: f32,
) {
    match preview {
        PreviewContent::Error(err) => {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(inner_w, inner_min_h), Sense::hover());
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)),
            );
            let text = tr(lang, Msg::PreviewFailed).replace("{err}", err);
            child.add(Label::new(RichText::new(text).size(13.0).color(pal.danger)).wrap());
        }
        PreviewContent::Image {
            texture, truncated, ..
        } => {
            let tex_size = texture.size_vec2();
            let w = tex_size.x.max(1.0);
            let h = tex_size.y.max(1.0);
            let max_h = (screen_h * 0.55).min((body_max_h - 24.0).max(120.0));
            let scale = (inner_w / w).min(max_h / h).min(1.0);
            let disp = egui::vec2(w * scale, h * scale);
            let note = if *truncated {
                Some(tr(lang, Msg::PreviewTruncatedNote))
            } else {
                None
            };
            ScrollArea::both()
                .id_salt("hz_preview_image_scroll")
                .max_height((body_max_h - 24.0).max(80.0))
                .min_scrolled_height(inner_min_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(inner_w);
                    let total_h = inner_min_h.max(disp.y + if note.is_some() { 28.0 } else { 0.0 });
                    ui.allocate_ui_with_layout(
                        egui::vec2(inner_w, total_h),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            let content_h = disp.y + if note.is_some() { 22.0 } else { 0.0 };
                            let top_pad = ((total_h - content_h) * 0.5).max(0.0);
                            ui.add_space(top_pad);
                            ui.image((texture.id(), disp));
                            if let Some(n) = note {
                                ui.add_space(4.0);
                                render_preview_note(ui, pal, n);
                            }
                        },
                    );
                });
        }
        PreviewContent::BinaryHex {
            hex_dump, truncated, ..
        } => {
            let note = if *truncated {
                tr(lang, Msg::PreviewHexTruncated).replace("{bytes}", "8 KiB")
            } else {
                tr(lang, Msg::PreviewHexLabel).to_string()
            };
            ScrollArea::both()
                .id_salt("hz_preview_hex_scroll")
                .max_height((body_max_h - 24.0).max(80.0))
                .min_scrolled_height(inner_min_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    render_preview_note(ui, pal, &note);
                    ui.add_space(6.0);
                    let job = mono_job(hex_dump, 12.0, pal.text, 12.0 * 1.45, f32::INFINITY);
                    ui.add(
                        Label::new(job)
                            .wrap_mode(TextWrapMode::Extend)
                            .selectable(true),
                    );
                });
        }
        PreviewContent::Text {
            content,
            highlighted,
            truncated,
            ..
        } => {
            let mono_size = preview_mono_size(ui.ctx());
            let expanded = || content.replace('\t', "    ");
            if active_mode == PreviewMode::Hex {
                let bytes = content.as_bytes();
                let dump_len = bytes.len().min(HEX_PREVIEW_BYTES);
                let note = if bytes.len() > dump_len {
                    tr(lang, Msg::PreviewHexTruncated).replace("{bytes}", "8 KiB")
                } else {
                    tr(lang, Msg::PreviewHexLabel).to_string()
                };
                ScrollArea::both()
                    .id_salt("hz_preview_text_hex_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_preview_note(ui, pal, &note);
                        ui.add_space(6.0);
                        let hex_dump = hex_dump_string(bytes, HEX_PREVIEW_BYTES);
                        let job = mono_job(&hex_dump, 12.0, pal.text, 12.0 * 1.45, f32::INFINITY);
                        ui.add(
                            Label::new(job)
                                .wrap_mode(TextWrapMode::Extend)
                                .selectable(true),
                        );
                        if *truncated {
                            ui.add_space(6.0);
                            render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                        }
                    });
            } else if kind == PreviewKind::Markdown && active_mode == PreviewMode::Rendered {
                ScrollArea::vertical()
                    .id_salt("hz_preview_md_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_markdown(ui, pal, content);
                        if overflowed || *truncated {
                            ui.add_space(6.0);
                            if overflowed {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewOverflowNote));
                                ui.add_space(2.0);
                            }
                            if *truncated {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        }
                    });
            } else if kind == PreviewKind::Code && active_mode == PreviewMode::Highlight {
                ScrollArea::both()
                    .id_salt("hz_preview_code_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let job = highlighted.clone().unwrap_or_else(|| {
                            let lang_key = match preview {
                                PreviewContent::Text { lang, .. } => lang.as_str(),
                                _ => "plain",
                            };
                            highlight_code_to_layout_job(
                                &expanded(),
                                lang_key,
                                pal.dark,
                                pal.text,
                                mono_size,
                            )
                        });
                        ui.add(
                            Label::new(job)
                                .wrap_mode(TextWrapMode::Extend)
                                .selectable(true),
                        );
                        if overflowed || *truncated {
                            ui.add_space(6.0);
                            if overflowed {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewOverflowNote));
                                ui.add_space(2.0);
                            }
                            if *truncated {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        }
                    });
            } else {
                let display = expanded();
                ScrollArea::vertical()
                    .id_salt("hz_preview_plain_scroll")
                    .max_height((body_max_h - 24.0).max(80.0))
                    .min_scrolled_height(inner_min_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let job = mono_job(
                            &display,
                            mono_size,
                            pal.text,
                            mono_size * 1.55,
                            f32::INFINITY,
                        );
                        ui.add(Label::new(job).wrap().selectable(true));
                        if overflowed || *truncated {
                            ui.add_space(6.0);
                            if overflowed {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewOverflowNote));
                                ui.add_space(2.0);
                            }
                            if *truncated {
                                render_preview_note(ui, pal, tr(lang, Msg::PreviewTruncatedNote));
                            }
                        }
                    });
            }
        }
    }
}

// ===========================================================================
// Centered modal (Standard parity)
// ===========================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewAction {
    Close,
    Prev,
    Next,
}

impl HyperZipApp {
    pub(crate) fn render_preview_modal(&mut self, ctx: &Context) {
        if !self.show_preview {
            return;
        }
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let title = self
            .preview_entry_idx
            .and_then(|i| self.entries.get(i))
            .map(|e| e.path.clone())
            .or_else(|| {
                self.preview_content
                    .as_ref()
                    .and_then(|c| c.filename().map(str::to_string))
            })
            .unwrap_or_else(|| tr(lang, Msg::PreviewTitle).to_string());

        let mut active_mode = PreviewMode::Plain;
        let mut kind = PreviewKind::None;
        let mut overflowed = false;
        if let Some(PreviewContent::Text {
            lang: text_lang,
            content,
            is_markdown,
            ..
        }) = self.preview_content.as_ref()
        {
            let is_md = *is_markdown;
            let is_code = !is_md && text_lang != "plain";
            let default_mode = if is_md {
                PreviewMode::Rendered
            } else if is_code {
                PreviewMode::Highlight
            } else {
                PreviewMode::Plain
            };
            let mut mode = self.preview_mode.unwrap_or(default_mode);
            if is_md {
                kind = PreviewKind::Markdown;
                if !matches!(
                    mode,
                    PreviewMode::Rendered | PreviewMode::Source | PreviewMode::Hex
                ) {
                    mode = PreviewMode::Rendered;
                }
            } else if is_code {
                kind = PreviewKind::Code;
                if !matches!(
                    mode,
                    PreviewMode::Highlight | PreviewMode::Plain | PreviewMode::Hex
                ) {
                    mode = PreviewMode::Highlight;
                }
            } else {
                kind = PreviewKind::Text;
                if !matches!(mode, PreviewMode::Plain | PreviewMode::Hex) {
                    mode = PreviewMode::Plain;
                }
            }
            let char_len = content.chars().count();
            if is_md && mode == PreviewMode::Rendered && char_len > PREVIEW_MD_MAX_CHARS {
                mode = PreviewMode::Source;
                overflowed = true;
            }
            if is_code && mode == PreviewMode::Highlight && char_len > PREVIEW_HL_MAX_CHARS {
                mode = PreviewMode::Plain;
                overflowed = true;
            }
            active_mode = mode;
        }
        if self.preview_content.is_some() {
            self.preview_mode = Some(active_mode);
        }

        let screen = ctx.screen_rect();
        let max_w = (screen.width() * 0.94).min(920.0);
        let content_w = (max_w - 48.0).max(240.0);
        let screen_h = screen.height();
        let body_max_h = (screen_h * 0.60).max(180.0);
        let inner_min_h = (260.0_f32 - 24.0).min((body_max_h - 24.0).max(60.0)).max(60.0);

        let preview_ref = self.preview_content.as_ref();
        let loading = self.preview_loading;
        let mut action: Option<PreviewAction> = None;
        let mut selected_mode: Option<PreviewMode> = None;

        theme::modal_shell(ctx, "hz_preview_modal", &pal, content_w, |ui| {
            ui.set_width(content_w);

                // Header: path title + Prev / Next / Close
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnClose))).clicked()
                        {
                            action = Some(PreviewAction::Close);
                        }
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::PreviewNext)))
                            .clicked()
                        {
                            action = Some(PreviewAction::Next);
                        }
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::PreviewPrev)))
                            .clicked()
                        {
                            action = Some(PreviewAction::Prev);
                        }
                        ui.with_layout(
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(&title)
                                            .heading()
                                            .strong()
                                            .color(pal.text),
                                    )
                                    .truncate(),
                                );
                            },
                        );
                    });
                });

                // Mode bar (Markdown: Rendered / Source; Code: Highlighted / Plain text)
                let show_modebar = preview_ref.is_some() && kind != PreviewKind::None;
                if show_modebar {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            match kind {
                                PreviewKind::Markdown => {
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModeHex))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Hex),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Hex);
                                    }
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModeSource))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Source),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Source);
                                    }
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModeRendered))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Rendered),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Rendered);
                                    }
                                }
                                PreviewKind::Code => {
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModeHex))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Hex),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Hex);
                                    }
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModePlain))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Plain),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Plain);
                                    }
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModeHighlight))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Highlight),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Highlight);
                                    }
                                }
                                PreviewKind::Text => {
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModeHex))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Hex),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Hex);
                                    }
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::PreviewModePlain))
                                            .small()
                                            .pill()
                                            .active(active_mode == PreviewMode::Plain),
                                    )
                                    .clicked()
                                    {
                                        selected_mode = Some(PreviewMode::Plain);
                                    }
                                }
                                PreviewKind::None => {}
                            }
                        });
                    });
                }

                ui.add_space(16.0);

                // Body card
                let body_frame = Frame::NONE
                    .fill(theme::with_alpha(pal.bg, 0.60))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(pal.radius))
                    .inner_margin(Margin::same(12));
                body_frame.show(ui, |ui| {
                    ui.set_width(content_w - 24.0);
                    let inner_w = ui.available_width().max(120.0);
                    if let Some(preview) = preview_ref {
                        render_preview_body(
                            ui,
                            preview,
                            &pal,
                            lang,
                            kind,
                            active_mode,
                            overflowed,
                            screen_h,
                            body_max_h,
                            inner_w,
                            inner_min_h,
                        );
                    } else {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(inner_w, inner_min_h), Sense::hover());
                        let mut child = ui.new_child(
                            egui::UiBuilder::new().max_rect(rect).layout(
                                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                            ),
                        );
                        let text = if loading {
                            tr(lang, Msg::PreviewLoading)
                        } else {
                            tr(lang, Msg::PreviewTitle)
                        };
                        child.add(
                            Label::new(RichText::new(text).size(13.0).color(pal.text)).wrap(),
                        );
                    }
                });

                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(tr(lang, Msg::PreviewHint))
                                .size(11.5)
                                .color(pal.text_muted),
                        )
                        .wrap(),
                    );
                });
            });

        match action {
            Some(PreviewAction::Close) => self.close_preview(),
            Some(PreviewAction::Prev) => self.preview_adjacent_entry(ctx, -1),
            Some(PreviewAction::Next) => self.preview_adjacent_entry(ctx, 1),
            None => {
                if let Some(mode) = selected_mode {
                    self.preview_mode = Some(mode);
                }
            }
        }
    }
}
