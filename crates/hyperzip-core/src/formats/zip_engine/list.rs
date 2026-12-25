use super::*;

/// Inspect a `.zip` archive (single or split volume) and list all entries with encoding detection.
pub fn list_zip(
    path: &Path,
    encoding: EncodingChoice,
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let mv = MultiVolumeReader::open(path)?;
    let vol_count = mv.volume_count();
    let archive_size = mv.total_len();
    let mut archive = ZipArchive::new(mv)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP archive: {e}")))?;

    let comment = if archive.comment().is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(archive.comment()).to_string())
    };

    let len = archive.len();
    #[allow(clippy::type_complexity)]
    let mut raw_entries: Vec<(
        usize,
        Vec<u8>,
        bool,
        u64,
        u64,
        Option<String>,
        u32,
        bool,
        String,
        Option<String>,
    )> = Vec::with_capacity(len);

    for i in 0..len {
        if let Ok(file) = archive.by_index_raw(i) {
            let raw_name = file.name_raw().to_vec();
            let is_dir = file.is_dir();
            let size = file.size();
            let compressed = file.compressed_size();
            let crc = file.crc32();
            let encrypted = file.encrypted();
            let method = format!("{:?}", file.compression());
            let modified = file.last_modified().map(|dt| {
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    dt.year(),
                    dt.month(),
                    dt.day(),
                    dt.hour(),
                    dt.minute(),
                    dt.second()
                )
            });
            let entry_comment = if file.comment().is_empty() {
                None
            } else {
                Some(file.comment().to_string())
            };
            raw_entries.push((
                i,
                raw_name,
                is_dir,
                size,
                compressed,
                modified,
                crc,
                encrypted,
                method,
                entry_comment,
            ));
        }
    }

    let raw_slices: Vec<&[u8]> = raw_entries.iter().map(|e| e.1.as_slice()).collect();
    let detected = if encoding == EncodingChoice::Auto {
        detect_filenames_encoding(&raw_slices)
    } else {
        encoding.to_encoding_rs().unwrap_or(encoding_rs::UTF_8)
    };

    let mut total_uncompressed = 0u64;
    let mut total_compressed = 0u64;
    let mut has_encrypted = false;
    let mut entries = Vec::with_capacity(raw_entries.len());

    for (i, raw_name, is_dir, size, compressed, modified, crc, encrypted, method, entry_comment) in
        raw_entries
    {
        let decoded = decode_filename(&raw_name, encoding, Some(detected));
        total_uncompressed = total_uncompressed.saturating_add(size);
        total_compressed = total_compressed.saturating_add(compressed);
        if encrypted {
            has_encrypted = true;
        }
        entries.push(ArchiveEntry {
            index: i,
            path: decoded,
            raw_name,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: compressed,
            modified,
            crc32: Some(crc),
            encrypted,
            method,
            comment: entry_comment,
        });
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Zip,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed,
        has_encrypted_entries: has_encrypted,
        comment,
        detected_encoding: detected.name().to_string(),
        is_split: vol_count > 1,
        volume_count: vol_count,
        has_recovery_record: crate::par2::has_par2_set(path),
    };

    Ok((info, entries))
}
