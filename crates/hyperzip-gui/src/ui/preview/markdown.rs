use super::highlight::{cached_highlight_job, normalize_code_lang};
use super::md_inline::md_inline_job;
use crate::ui::theme::{self, Palette};
use egui::{
    Color32, CornerRadius, Frame, Label, Margin, RichText, ScrollArea, Sense, Stroke, TextStyle,
    TextWrapMode, Ui,
};

fn leading_ws_len(line: &str) -> usize {
    line.bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count()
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

    let (marker_end, ordered) = if matches!(first, '-' | '*' | '+') {
        (first.len_utf8(), false)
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
        (idx + next.len_utf8(), true)
    } else {
        return None;
    };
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
                egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(left + 3.0, bottom)),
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

pub(super) fn render_markdown(ui: &mut Ui, pal: &Palette, content: &str) {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let body_size = md_body_size(ui);
    let mut id_counter = 0usize;
    render_md_blocks(ui, pal, &lines, 0, false, body_size, &mut id_counter);
}
