//! System default font loader: the Lite interface always renders with the OS
//! default UI font (queried at runtime via `NONCLIENTMETRICS`, so a zh-CN system
//! gets Microsoft YaHei UI, ja-JP gets Meiryo UI, Win11 en gets Segoe UI Variable
//! Text, etc.). Users cannot switch fonts from the UI. A CJK fallback stack is
//! appended behind the system font so archive filenames still render without tofu
//! glyphs; Cascadia Mono / Consolas remain the fixed monospace defaults.

use egui::{Context, FontData, FontDefinitions, FontFamily};

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::GetFileAttributesW;

/// Fallback file list used when the system-default font cannot be queried or resolved.
const FALLBACK_UI_FILES: &[&str] = &[
    r"C:\Windows\Fonts\SegUIVar.ttf",
    r"C:\Windows\Fonts\segoeui.ttf",
];
const FALLBACK_MONO_FILES: &[&str] = &[
    r"C:\Windows\Fonts\CascadiaMono.ttf",
    r"C:\Windows\Fonts\consola.ttf",
];

const CJK_FILES: &[&str] = &[
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\msyh.ttf",
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\simsun.ttc",
];
const SYM_FILES: &[&str] = &[
    r"C:\Windows\Fonts\seguisym.ttf",
    r"C:\Windows\Fonts\seguiemj.ttf",
];

// ----------------------------------------------------------------------------------
// System default font query
// ----------------------------------------------------------------------------------

/// Ask the OS for its default UI font family name (the message font from
/// `NONCLIENTMETRICS`). This reflects the system locale and per-user text
/// settings, e.g. "Microsoft YaHei UI" on zh-CN, "Meiryo UI" on ja-JP.
#[cfg(windows)]
pub fn system_default_font_name() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    unsafe {
        let mut ncm = NONCLIENTMETRICSW {
            cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            Some(&mut ncm as *mut NONCLIENTMETRICSW as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
        let lf = &ncm.lfMessageFont;
        let chars = &lf.lfFaceName;
        let len = chars.iter().position(|c| *c == 0).unwrap_or(chars.len());
        let name = String::from_utf16_lossy(&chars[..len]);
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }
}

#[cfg(not(windows))]
pub fn system_default_font_name() -> Option<String> {
    None
}

// ----------------------------------------------------------------------------------
// Family → font file resolution
// ----------------------------------------------------------------------------------

#[cfg(windows)]
fn string_exists(path: &str) -> bool {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // GetFileAttributesW returns u32::MAX (INVALID_FILE_ATTRIBUTES) when missing.
    unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) != u32::MAX }
}

#[cfg(not(windows))]
fn string_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

/// Map a family name (e.g. "Microsoft YaHei UI") to the font file Windows actually
/// has on disk. We scan `C:\Windows\Fonts` and match each file's embedded family
/// name against the requested one (handles .ttc collections and variable fonts).
/// Tries the exact name first, then progressively strips UI-variant suffixes
/// ("Segoe UI Variable Text" → "Segoe UI Variable") since collections expose the
/// base family in their name table.
#[cfg(windows)]
fn resolve_family_to_file(family: &str) -> Option<String> {
    let candidates: Vec<String> = {
        let mut v = vec![family.to_string()];
        let mut trimmed = family;
        for suffix in [" UI Text", " UI Display", " UI", " Text", " Display"] {
            if let Some(base) = trimmed.strip_suffix(suffix) {
                if !base.is_empty() && !v.iter().any(|s| s == base) {
                    v.push(base.to_string());
                }
                trimmed = base;
            }
        }
        v
    };
    let dir = std::path::Path::new(r"C:\Windows\Fonts");
    let entries = std::fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let path = e.path();
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("ttf")
            && !ext.eq_ignore_ascii_case("ttc")
            && !ext.eq_ignore_ascii_case("otf")
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if let Some(name) = read_font_family_name(&bytes) {
            if candidates.iter().any(|c| c.eq_ignore_ascii_case(&name)) {
                return Some(path.to_string_lossy().into_owned());
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn resolve_family_to_file(_family: &str) -> Option<String> {
    None
}

/// Minimal TrueType `name` table reader: pull the family name (id 1) from a font
/// file's bytes. Returns `None` on parse failure (we silently skip those files).
fn read_font_family_name(bytes: &[u8]) -> Option<String> {
    // Offset table: sfVersion(4) numTables(2) ...
    if bytes.len() < 12 {
        return None;
    }
    let num_tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let mut name_off: Option<usize> = None;
    let mut name_len: Option<usize> = None;
    for i in 0..num_tables {
        let base = 12 + i * 16;
        if base + 16 > bytes.len() {
            return None;
        }
        let tag = &bytes[base..base + 4];
        if tag == b"name" {
            name_off = Some(u32::from_be_bytes([
                bytes[base + 8],
                bytes[base + 9],
                bytes[base + 10],
                bytes[base + 11],
            ]) as usize);
            name_len = Some(u32::from_be_bytes([
                bytes[base + 12],
                bytes[base + 13],
                bytes[base + 14],
                bytes[base + 15],
            ]) as usize);
            break;
        }
    }
    let (name_off, name_len) = match (name_off, name_len) {
        (Some(a), Some(b)) if a + b <= bytes.len() => (a, b),
        _ => return None,
    };
    let table = &bytes[name_off..name_off + name_len];
    if table.len() < 6 {
        return None;
    }
    let count = u16::from_be_bytes([table[2], table[3]]) as usize;
    let storage = u16::from_be_bytes([table[4], table[5]]) as usize;
    let mut best: Option<String> = None;
    for i in 0..count {
        let rec = 6 + i * 12;
        if rec + 12 > table.len() {
            break;
        }
        let name_id = u16::from_be_bytes([table[rec + 6], table[rec + 7]]);
        if name_id != 1 && name_id != 16 {
            continue;
        }
        let len = u16::from_be_bytes([table[rec + 8], table[rec + 9]]) as usize;
        let off = u16::from_be_bytes([table[rec + 10], table[rec + 11]]) as usize;
        let start = storage + off;
        if start + len > table.len() || len == 0 {
            continue;
        }
        let raw = &table[start..start + len];
        // Windows always reads name table strings as UTF-16BE (platform 3).
        let text: String = raw
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))
            .filter(|cp| *cp != 0)
            .map(|cp| char::from_u32(cp as u32).unwrap_or('?'))
            .collect();
        if !text.is_empty() {
            best = Some(text);
            if name_id == 1 {
                break;
            }
        }
    }
    best
}

// ----------------------------------------------------------------------------------
// Loading
// ----------------------------------------------------------------------------------

fn load_first(fonts: &mut FontDefinitions, key: &str, candidates: &[&str]) -> bool {
    for path_str in candidates {
        if load_one(fonts, key, path_str) {
            return true;
        }
    }
    false
}

fn load_one(fonts: &mut FontDefinitions, key: &str, path: &str) -> bool {
    if !string_exists(path) {
        return false;
    }
    match std::fs::read(path) {
        Ok(bytes) => {
            fonts
                .font_data
                .insert(key.to_owned(), FontData::from_owned(bytes).into());
            true
        }
        Err(_) => false,
    }
}

fn build_family(fonts: &mut FontDefinitions, family: FontFamily, extras: &[&str]) {
    let defaults = fonts.families.remove(&family).unwrap_or_default();
    let mut list: Vec<String> = extras.iter().map(|s| (*s).to_owned()).collect();
    for name in defaults {
        if !list.contains(&name) {
            list.push(name);
        }
    }
    fonts.families.insert(family, list);
}

/// Load the system-default font stack: the OS default UI font (primary) and
/// Cascadia Mono (monospace), each with CJK + symbol fallbacks appended.
pub fn configure_system_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();

    // Primary proportional font = the system default UI font, resolved to its
    // file. Falls back to the hardcoded Segoe UI stack when unavailable.
    let ui_path = system_default_font_name().and_then(|f| resolve_family_to_file(&f));
    let latin = match ui_path {
        Some(p) if load_one(&mut fonts, "win_sys_ui", &p) => true,
        _ => load_first(&mut fonts, "win_sys_ui", FALLBACK_UI_FILES),
    };
    let mono = load_first(&mut fonts, "win_mono", FALLBACK_MONO_FILES);
    let cjk = load_first(&mut fonts, "win_cjk", CJK_FILES);
    let sym = load_first(&mut fonts, "win_sym", SYM_FILES);

    let mut prop_extras: Vec<&str> = Vec::new();
    if latin {
        prop_extras.push("win_sys_ui");
    }
    if cjk {
        prop_extras.push("win_cjk");
    }
    if sym {
        prop_extras.push("win_sym");
    }
    build_family(&mut fonts, FontFamily::Proportional, &prop_extras);

    let mut mono_extras: Vec<&str> = Vec::new();
    if mono {
        mono_extras.push("win_mono");
    }
    if cjk {
        mono_extras.push("win_cjk");
    }
    if sym {
        mono_extras.push("win_sym");
    }
    build_family(&mut fonts, FontFamily::Monospace, &mono_extras);

    ctx.set_fonts(fonts);
}
