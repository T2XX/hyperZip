//! Built-in lightweight instant previewer (PRD Section 4.4.2):
//! - Centered modal layout & interactions
//! - Syntax-highlighted source code & text (with Highlighted / Plain toggle), JSON pretty-print
//! - Rich Markdown viewer (with Rendered / Source toggle)
//! - Image viewer (PNG, JPG, WebP, GIF, BMP, ICO) & SVG
//! - Hex + ASCII fallback viewer for binary files
//! - View-mode dropdown: switch between the entry's natural format (text / image) and raw Hex
//! - Text-capable formats stay in text view even with non-UTF-8 bytes (best-effort decode)
//! - Async loading, size overflow fallback and 4 MiB truncation notes

mod content;
mod highlight;
mod markdown;
mod md_inline;
mod render;
mod text;

pub use self::content::{build_preview, PreviewContent, PreviewMode, MAX_PREVIEW_BYTES};
