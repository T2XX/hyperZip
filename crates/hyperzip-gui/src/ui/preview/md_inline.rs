use crate::ui::theme::{self, Palette};
use egui::text::LayoutJob;
use egui::{Color32, FontFamily, FontId, Stroke, TextFormat, Ui};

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

pub(super) fn md_inline_job(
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
