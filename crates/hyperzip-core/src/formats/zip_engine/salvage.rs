use super::*;

/// Raw `PK\x03\x04` local file header scanner to salvage intact files from a damaged `.zip`
/// whose Central Directory or middle blocks have been corrupted (PRD Section 4.3.1).
pub fn salvage_damaged_zip(
    archive_path: &Path,
    output_dir: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<RepairReport> {
    let start = Instant::now();
    std::fs::create_dir_all(output_dir)?;

    let mut file = File::open(archive_path)?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;

    let mut pos = 0usize;
    let mut recovered = 0usize;
    let mut recovered_bytes = 0u64;
    let mut corrupted = Vec::new();
    let guard = ZipBombGuard::new(opts.security.clone());

    while pos + 30 <= data.len() {
        cancel.check()?;
        // Scan for Local File Header signature PK\x03\x04
        if &data[pos..pos + 4] != b"PK\x03\x04" {
            pos += 1;
            continue;
        }

        let header_offset = pos as u64;
        let _flags = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
        let method = u16::from_le_bytes([data[pos + 8], data[pos + 9]]);
        let expected_crc = u32::from_le_bytes([
            data[pos + 14],
            data[pos + 15],
            data[pos + 16],
            data[pos + 17],
        ]);
        let comp_size = u32::from_le_bytes([
            data[pos + 18],
            data[pos + 19],
            data[pos + 20],
            data[pos + 21],
        ]) as usize;
        let uncomp_size = u32::from_le_bytes([
            data[pos + 22],
            data[pos + 23],
            data[pos + 24],
            data[pos + 25],
        ]) as u64;
        let name_len = u16::from_le_bytes([data[pos + 26], data[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;

        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        if data_start > data.len() || name_len == 0 || name_len > 4096 {
            pos += 4;
            continue;
        }

        let raw_name = &data[name_start..name_start + name_len];
        let decoded_name = decode_filename(raw_name, opts.encoding, None);

        let safe_path = match sanitize_archive_path(&decoded_name, output_dir, &opts.security) {
            Ok(p) => p,
            Err(e) => {
                corrupted.push(CorruptEntryReport {
                    entry_path: decoded_name,
                    reason: e.to_string(),
                    offset: Some(header_offset),
                });
                pos = data_start;
                continue;
            }
        };

        if decoded_name.ends_with('/') {
            let _ = std::fs::create_dir_all(&safe_path);
            pos = data_start;
            continue;
        }

        let data_end = if comp_size > 0 && data_start + comp_size <= data.len() {
            data_start + comp_size
        } else {
            // Find next PK header if comp_size was 0 (data descriptor) or truncated
            data[data_start..]
                .windows(4)
                .position(|w| w == b"PK\x03\x04" || w == b"PK\x01\x02" || w == b"PK\x05\x06")
                .map(|rel| data_start + rel)
                .unwrap_or(data.len())
        };

        let slice = &data[data_start..data_end];
        let _ = guard.check_entry_header(&decoded_name, slice.len() as u64, uncomp_size);

        let decoded_res: HyperResult<Vec<u8>> = match method {
            0 => Ok(slice.to_vec()),
            8 => {
                let mut dec = flate2::read::DeflateDecoder::new(slice);
                let mut out = Vec::new();
                match dec.read_to_end(&mut out) {
                    Ok(_) => Ok(out),
                    Err(e) if !out.is_empty() => {
                        corrupted.push(CorruptEntryReport {
                            entry_path: decoded_name.clone(),
                            reason: format!("Partially recovered deflated stream: {e}"),
                            offset: Some(header_offset),
                        });
                        Ok(out)
                    }
                    Err(e) => Err(HyperError::CorruptedArchive(e.to_string())),
                }
            }
            93 => {
                let mut dec = zstd::stream::read::Decoder::new(slice)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                Ok(out)
            }
            _ => Err(HyperError::Codec(format!(
                "Unsupported ZIP method {method} during raw salvage"
            ))),
        };

        match decoded_res {
            Ok(bytes) => {
                let actual_crc = crc32fast::hash(&bytes);
                if expected_crc != 0 && actual_crc != expected_crc {
                    corrupted.push(CorruptEntryReport {
                        entry_path: decoded_name.clone(),
                        reason: format!(
                            "CRC mismatch after salvage (expected {:08x}, got {:08x}); partial bytes written",
                            expected_crc, actual_crc
                        ),
                        offset: Some(header_offset),
                    });
                }
                if let Ok(mut out_f) =
                    hyperzip_win::fs_io::create_preallocated_file(&safe_path, bytes.len() as u64)
                {
                    let _ = out_f.write_all(&bytes);
                    recovered += 1;
                    recovered_bytes += bytes.len() as u64;
                }
            }
            Err(e) => {
                corrupted.push(CorruptEntryReport {
                    entry_path: decoded_name,
                    reason: e.to_string(),
                    offset: Some(header_offset),
                });
            }
        }

        pos = data_end.max(pos + 4);
    }

    let _ = SeekFrom::Start(0);
    Ok(RepairReport {
        source_archive: archive_path.to_path_buf(),
        output_path: output_dir.to_path_buf(),
        recovered_entries: recovered,
        corrupted_entries: corrupted,
        total_recovered_bytes: recovered_bytes,
        used_recovery_record: false,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
