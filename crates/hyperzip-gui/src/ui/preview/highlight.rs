use crate::ui::theme::Palette;
use egui::text::LayoutJob;
use egui::{Color32, FontFamily, FontId, TextFormat, Ui};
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

pub(super) const PREVIEW_HL_MAX_CHARS: usize = 300_000;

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

pub(super) fn detect_preview_language(path: &str) -> String {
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

pub(super) fn normalize_code_lang(raw: &str) -> String {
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
            if dark {
                rgb(0x6a, 0x99, 0x55)
            } else {
                rgb(0x00, 0x80, 0x00)
            },
            true,
        )),
        (0xa7, 0xad, 0xba) if !dark => Some((rgb(0x00, 0x80, 0x00), true)),
        (0xa3, 0xbe, 0x8c) => Some((
            if dark {
                rgb(0xce, 0x91, 0x78)
            } else {
                rgb(0xa3, 0x15, 0x15)
            },
            false,
        )),
        (0xd0, 0x87, 0x70) => Some((
            if dark {
                rgb(0xb5, 0xce, 0xa8)
            } else {
                rgb(0x09, 0x86, 0x58)
            },
            false,
        )),
        (0xb4, 0x8e, 0xad) => Some((
            if dark {
                rgb(0x56, 0x9c, 0xd6)
            } else {
                rgb(0x00, 0x00, 0xff)
            },
            false,
        )),
        (0x8f, 0xa1, 0xb3) => Some((
            if dark {
                rgb(0xdc, 0xdc, 0xaa)
            } else {
                rgb(0x79, 0x5e, 0x26)
            },
            false,
        )),
        (0xbf, 0x61, 0x6a) => Some((
            if dark {
                rgb(0x9c, 0xdc, 0xfe)
            } else {
                rgb(0x04, 0x51, 0xa5)
            },
            false,
        )),
        (0xeb, 0xcb, 0x8b) => Some((
            if dark {
                rgb(0x56, 0x9c, 0xd6)
            } else {
                rgb(0x00, 0x00, 0xff)
            },
            false,
        )),
        (0x96, 0xb5, 0xb4) => Some((
            if dark {
                rgb(0x9c, 0xdc, 0xfe)
            } else {
                rgb(0x04, 0x51, 0xa5)
            },
            false,
        )),
        _ => None,
    }
}

pub(super) fn highlight_code_to_layout_job(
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
                    let (color, mapped_italic) =
                        map_syntect_color(fg, dark).unwrap_or((base_color, false));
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

pub(super) fn cached_highlight_job(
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
