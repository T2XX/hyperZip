use super::layout::{build_msi_layout, MSI_METHOD};
use crate::error::HyperResult;
use crate::types::{ArchiveEntry, ArchiveFormat, ArchiveInfo};
use std::path::Path;

pub fn try_list_msi(
    path: &Path,
    archive_size: u64,
) -> HyperResult<Option<(ArchiveInfo, Vec<ArchiveEntry>)>> {
    let Some(layout) = build_msi_layout(path) else {
        return Ok(None);
    };

    let mut entries = Vec::new();
    let mut idx = 0usize;
    for dir in &layout.dirs {
        entries.push(ArchiveEntry {
            index: idx,
            path: dir.clone(),
            raw_name: dir.as_bytes().to_vec(),
            is_dir: true,
            is_symlink: false,
            symlink_target: None,
            size: 0,
            compressed_size: 0,
            modified: None,
            crc32: None,
            encrypted: false,
            method: "MSI-Directory".to_string(),
            comment: Some("Resolved from MSI Directory table".into()),
        });
        idx += 1;
    }
    let mut total_uncompressed = 0u64;
    for file in &layout.files {
        total_uncompressed = total_uncompressed.saturating_add(file.size);
        entries.push(ArchiveEntry {
            index: idx,
            path: file.path.clone(),
            raw_name: file.path.as_bytes().to_vec(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: file.size,
            compressed_size: 0,
            modified: None,
            crc32: None,
            encrypted: false,
            method: MSI_METHOD.to_string(),
            comment: if file.content.is_some() {
                Some("Mapped from MSI File / Directory / Component tables".into())
            } else {
                Some("Mapped from MSI tables; local CAB payload not found".into())
            },
        });
        idx += 1;
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Msi,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some("Windows Installer (exact File / Directory / Component layout)".to_string()),
        detected_encoding: "UTF-16 / MSI".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok(Some((info, entries)))
}
