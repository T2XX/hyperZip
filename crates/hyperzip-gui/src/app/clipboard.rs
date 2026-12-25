//! Clipboard read/write and secret-preview helpers.

pub(crate) fn clipboard_read_password() -> Option<String> {
    let mut board = arboard::Clipboard::new().ok()?;
    let text = board.get_text().ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn clipboard_write_secret(text: &str) -> Result<(), String> {
    let mut board = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    board.set_text(text.to_string()).map_err(|e| e.to_string())
}

pub(crate) fn looks_like_password(text: &str) -> bool {
    let len = text.chars().count();
    if len == 0 || len > 128 || text.contains('\n') {
        return false;
    }
    let mut prev_ws = false;
    for ch in text.chars() {
        let ws = ch.is_whitespace();
        if ws && prev_ws {
            return false;
        }
        prev_ws = ws;
    }
    true
}

pub(crate) fn preview_clip(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 12 {
        text.to_string()
    } else {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 2..].iter().collect();
        format!("{head}***{tail}")
    }
}
