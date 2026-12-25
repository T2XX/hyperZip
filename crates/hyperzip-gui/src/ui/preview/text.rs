pub(super) const HEX_PREVIEW_BYTES: usize = 8 * 1024;

/// Render a classic `offset  hex bytes  |ascii|` dump for at most `limit` bytes.
pub(super) fn hex_dump_string(bytes: &[u8], limit: usize) -> String {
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

pub(super) fn is_likely_utf8_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let probe = &bytes[..bytes.len().min(2048)];
    !probe.contains(&0) && std::str::from_utf8(probe).is_ok()
}

/// Formats we keep in text view even when their bytes are not clean UTF-8.
pub(super) fn is_text_preview_ext(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit(['\\', '/']).next().unwrap_or("");
    if base == "dockerfile" || base.starts_with("dockerfile.") {
        return true;
    }
    if base == "makefile" || base == "gnumakefile" {
        return true;
    }
    let ext = base.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    matches!(ext, "md" | "markdown" | "mdx")
        || hyperzip_core::content_search::TEXT_EXTENSIONS.contains(&ext)
}

/// Best-effort decode of text bytes (BOMs, UTF-16 heuristics, lossy UTF-8).
pub(super) fn decode_best_effort_text(bytes: &[u8]) -> String {
    let decoded = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        decode_utf16_lossy(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        decode_utf16_lossy(rest, false)
    } else {
        let probe = &bytes[..bytes.len().min(4096)];
        let mut zeros_even = 0usize;
        let mut zeros_odd = 0usize;
        for (idx, b) in probe.iter().enumerate() {
            if *b == 0 {
                if idx % 2 == 0 {
                    zeros_even += 1;
                } else {
                    zeros_odd += 1;
                }
            }
        }
        let half = probe.len() / 2;
        // BOM-less UTF-16: one parity is mostly NUL, the other is mostly non-NUL.
        let utf16_le = half > 0 && zeros_odd * 100 >= half * 55 && zeros_even * 100 < half * 25;
        let utf16_be = half > 0 && zeros_even * 100 >= half * 55 && zeros_odd * 100 < half * 25;
        if utf16_le {
            decode_utf16_lossy(bytes, true)
        } else if utf16_be {
            decode_utf16_lossy(bytes, false)
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        }
    };
    sanitize_decoded_text(&decoded)
}

fn decode_utf16_lossy(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// Strip NUL padding and keep the remainder readable (control bytes become `·`).
fn sanitize_decoded_text(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\0' => None,
            '\n' | '\r' | '\t' => Some(c),
            c if c.is_control() => Some('·'),
            c => Some(c),
        })
        .collect()
}
