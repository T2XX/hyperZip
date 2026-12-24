//! Mark of the Web (MotW) NTFS Alternate Data Stream (`:Zone.Identifier`) propagation.
//!
//! When Windows downloads an archive from the Internet, Explorer/browsers attach a
//! `Zone.Identifier` ADS (typically `ZoneId=3`). Propagating this stream to every
//! extracted file preserves Windows SmartScreen and Office Protected View protections.

use std::path::Path;

/// Raw contents of a `:Zone.Identifier` Alternate Data Stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneIdentifier {
    pub raw: Vec<u8>,
}

impl ZoneIdentifier {
    /// Parse the numeric `ZoneId` value if present (e.g. `3` = Internet, `4` = Restricted).
    pub fn zone_id(&self) -> Option<u32> {
        let text = String::from_utf8_lossy(&self.raw);
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("ZoneId=") {
                if let Ok(id) = rest.trim().parse::<u32>() {
                    return Some(id);
                }
            }
        }
        None
    }

    /// Returns true if the source originated from the Internet (`ZoneId=3`) or Restricted (`ZoneId=4`).
    pub fn is_untrusted_origin(&self) -> bool {
        matches!(self.zone_id(), Some(3) | Some(4))
    }

    /// Default Internet Zone (`ZoneId=3`) identifier payload.
    pub fn internet_zone() -> Self {
        Self {
            raw: b"[ZoneTransfer]\r\nZoneId=3\r\n".to_vec(),
        }
    }
}

/// Build the NTFS Alternate Data Stream path `<file>:Zone.Identifier`.
#[cfg(windows)]
fn zone_stream_path(path: &Path) -> std::ffi::OsString {
    let mut s = path.as_os_str().to_os_string();
    s.push(":Zone.Identifier");
    s
}

/// Read the `:Zone.Identifier` ADS from `path`, if present.
/// Returns `Ok(None)` if the file has no MotW marker or on non-Windows platforms.
pub fn read_zone_identifier(path: &Path) -> std::io::Result<Option<ZoneIdentifier>> {
    #[cfg(windows)]
    {
        let ads_path = zone_stream_path(path);
        match std::fs::read(&ads_path) {
            Ok(raw) if !raw.is_empty() => Ok(Some(ZoneIdentifier { raw })),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            // Non-NTFS filesystems (FAT32/exFAT) return ERROR_INVALID_NAME / ERROR_INVALID_PARAMETER
            Err(e) => match e.raw_os_error() {
                Some(2) | Some(3) | Some(87) | Some(123) | Some(267) => Ok(None),
                _ => Err(e),
            },
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(None)
    }
}

/// Write a `:Zone.Identifier` ADS to `target`.
/// Returns `Ok(true)` if written, `Ok(false)` if unsupported (non-NTFS / non-Windows).
pub fn write_zone_identifier(target: &Path, zone: &ZoneIdentifier) -> std::io::Result<bool> {
    #[cfg(windows)]
    {
        if !target.is_file() {
            return Ok(false);
        }
        let ads_path = zone_stream_path(target);
        match std::fs::write(&ads_path, &zone.raw) {
            Ok(()) => Ok(true),
            // Best-effort on non-NTFS volumes (FAT32/exFAT/network shares without ADS)
            Err(e) => match e.raw_os_error() {
                Some(1) | Some(50) | Some(87) | Some(123) | Some(267) => Ok(false),
                _ => Err(e),
            },
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (target, zone);
        Ok(false)
    }
}

/// Propagate MotW (`:Zone.Identifier`) from `source_archive` to `extracted_file`.
/// Does nothing if the source archive has no MotW marker.
pub fn propagate_motw(source_archive: &Path, extracted_file: &Path) -> std::io::Result<bool> {
    match read_zone_identifier(source_archive)? {
        Some(zone) => write_zone_identifier(extracted_file, &zone),
        None => Ok(false),
    }
}
