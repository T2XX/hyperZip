use super::*;
use std::fs::OpenOptions;

/// Update only the ZIP End-Of-Central-Directory comment field in place (`O(1)` disk writes,
/// zero entry copying and zero recompression).
///
/// Returns `Ok(true)` when the archive was patched in place, or `Ok(false)` when the archive
/// layout is non-standard (multi-disk, trailing bytes, EOCD not at EOF) and the caller should
/// fall back to a full raw-copy rebuild. The archive is never modified on `Ok(false)`.
pub fn set_zip_comment_in_place(archive_path: &Path, comment_bytes: &[u8]) -> HyperResult<bool> {
    if comment_bytes.len() > u16::MAX as usize {
        return Err(HyperError::InvalidArgument(format!(
            "ZIP comment exceeds maximum length of {} bytes",
            u16::MAX
        )));
    }

    // Pre-check with read-only handle so non-patchable archives are never opened for write.
    let eocd_abs_offset: u64 = {
        let file = File::open(archive_path)?;
        let len = file.metadata()?.len();
        if len < 22 {
            return Ok(false);
        }
        let tail_len = len.min(22 + u16::MAX as u64) as usize;
        let mut tail = vec![0u8; tail_len];
        let mut rf = file;
        rf.seek(SeekFrom::End(-(tail_len as i64)))?;
        rf.read_exact(&mut tail)?;

        let mut found: Option<usize> = None;
        let mut i = tail_len - 22;
        loop {
            if tail[i..].starts_with(b"PK\x05\x06") {
                let disk_num = u16::from_le_bytes([tail[i + 4], tail[i + 5]]);
                let cd_disk = u16::from_le_bytes([tail[i + 6], tail[i + 7]]);
                let clen = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
                if disk_num == 0 && cd_disk == 0 && i + 22 + clen == tail_len {
                    found = Some(i);
                    break;
                }
            }
            if i == 0 {
                break;
            }
            i -= 1;
        }
        match found {
            Some(pos) => len - (tail_len - pos) as u64,
            None => return Ok(false),
        }
    };

    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(archive_path)?;
    f.seek(SeekFrom::Start(eocd_abs_offset + 20))?;
    f.write_all(&(comment_bytes.len() as u16).to_le_bytes())?;
    f.write_all(comment_bytes)?;
    let new_len = eocd_abs_offset + 22 + comment_bytes.len() as u64;
    f.set_len(new_len)?;
    f.sync_data()?;
    Ok(true)
}

/// Set or clear the ZIP archive comment: uses `O(1)` in-place EOCD patching when possible,
/// and falls back to raw-copy rebuild otherwise. Entry data is never recompressed.
pub fn set_zip_comment(
    archive_path: &Path,
    comment: Option<&str>,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    let text = comment.unwrap_or("");
    if set_zip_comment_in_place(archive_path, text.as_bytes())? {
        if let Some(cb) = progress {
            cb(ProgressEvent {
                stage: "comment".to_string(),
                current_item: String::new(),
                processed_entries: 1,
                total_entries: 1,
                processed_bytes: 0,
                total_bytes: 0,
                speed_bytes_per_sec: 0.0,
                percent: 100.0,
                current_volume: 0,
                total_volumes: 0,
            });
        }
        return Ok(());
    }
    modify_zip_rebuild(
        archive_path,
        &[],
        &[],
        Some(Some(text)),
        &CompressOptions::default(),
        cancel,
        progress,
    )
}

/// Modify an existing `.zip` in-place: add/replace files, delete entries, or update archive comment.
pub fn modify_zip(
    archive_path: &Path,
    add_files: &[InputFile],
    delete_paths: &[String],
    new_comment: Option<Option<&str>>,
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    // Pure comment change with no entry additions/deletions: patch EOCD in O(1) when safe.
    if add_files.is_empty() && delete_paths.is_empty() {
        if let Some(comment_opt) = new_comment {
            return set_zip_comment(archive_path, comment_opt, cancel, progress);
        }
    }
    modify_zip_rebuild(
        archive_path,
        add_files,
        delete_paths,
        new_comment,
        opts,
        cancel,
        progress,
    )
}

fn modify_zip_rebuild(
    archive_path: &Path,
    add_files: &[InputFile],
    delete_paths: &[String],
    new_comment: Option<Option<&str>>,
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    let delete_set: HashSet<String> = delete_paths
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let replace_set: HashSet<String> = add_files
        .iter()
        .map(|f| {
            f.archive_path
                .replace('\\', "/")
                .trim_matches('/')
                .to_string()
        })
        .collect();

    let parent = archive_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp_file = tempfile::NamedTempFile::new_in(parent)?;
    {
        let src_file = File::open(archive_path)?;
        let mut reader = ZipArchive::new(src_file)
            .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;

        let mut writer = ZipWriter::new(tmp_file.as_file_mut());

        // Preserve or update comment
        match new_comment {
            Some(Some(c)) => writer.set_comment(c),
            Some(None) => writer.set_comment(""),
            None => {
                if !reader.comment().is_empty() {
                    let old = String::from_utf8_lossy(reader.comment()).to_string();
                    writer.set_comment(old);
                }
            }
        }

        let start = Instant::now();
        let mut keep_sizes: Vec<Option<u64>> = Vec::with_capacity(reader.len());
        for i in 0..reader.len() {
            let raw = reader
                .by_index_raw(i)
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            let norm = decode_filename(raw.name_raw(), EncodingChoice::Auto, None)
                .replace('\\', "/")
                .trim_matches('/')
                .to_string();
            if !delete_set.contains(&norm) && !replace_set.contains(&norm) {
                keep_sizes.push(Some(raw.size()));
            } else {
                keep_sizes.push(None);
            }
        }
        let total_entries = keep_sizes.iter().flatten().count() + add_files.len();
        let total_bytes: u64 = keep_sizes.iter().flatten().sum::<u64>()
            + add_files.iter().map(|f| f.size).sum::<u64>();
        let mut done_entries = 0usize;
        let mut done_bytes = 0u64;
        let mut last_emit: Option<Instant> = None;

        // Copy untouched entries raw (zero recompression overhead!)
        for (i, &keep_size) in keep_sizes.iter().enumerate() {
            cancel.check()?;
            if let Some(size) = keep_size {
                let raw = reader
                    .by_index_raw(i)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                let name = raw.name().to_string();
                writer
                    .raw_copy_file(raw)
                    .map_err(|e| HyperError::Codec(format!("ZIP raw_copy_file failed: {e}")))?;
                done_entries += 1;
                done_bytes += size;
                crate::progress::emit_streaming_progress(
                    progress,
                    &mut last_emit,
                    "modify",
                    &name,
                    done_entries,
                    total_entries,
                    done_bytes,
                    total_bytes,
                    start,
                );
            }
        }

        // Append new / updated files
        let mut buf = vec![0u8; 256 * 1024];
        for item in add_files {
            cancel.check()?;
            let arc_name = item.archive_path.replace('\\', "/");
            if item.is_dir {
                let dir_name = if arc_name.ends_with('/') {
                    arc_name.clone()
                } else {
                    format!("{arc_name}/")
                };
                let mut dir_opts = SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Stored)
                    .last_modified_time(if opts.privacy_mode {
                        zip::DateTime::default()
                    } else {
                        fs_modified_to_zip_datetime(&item.disk_path)
                    });
                if opts.privacy_mode {
                    dir_opts = dir_opts.unix_permissions(0o755);
                }
                writer
                    .add_directory(dir_name, dir_opts)
                    .map_err(|e| HyperError::Codec(e.to_string()))?;
                done_entries += 1;
                crate::progress::emit_streaming_progress(
                    progress,
                    &mut last_emit,
                    "modify",
                    &arc_name,
                    done_entries,
                    total_entries,
                    done_bytes,
                    total_bytes,
                    start,
                );
                continue;
            }
            let mut src = File::open(&item.disk_path)?;
            let first_read = if opts.smart_store && opts.codec != CodecChoice::Store {
                src.read(&mut buf)?
            } else {
                0
            };
            let sample = if first_read > 0 {
                Some(&buf[..first_read.min(4096)])
            } else {
                None
            };
            let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);
            let mut fopts = SimpleFileOptions::default()
                .compression_method(method)
                .last_modified_time(if opts.privacy_mode {
                    zip::DateTime::default()
                } else {
                    fs_modified_to_zip_datetime(&item.disk_path)
                });
            if opts.privacy_mode {
                fopts = fopts.unix_permissions(0o644);
            }
            if let Some(lv) = level {
                fopts = fopts.compression_level(Some(lv));
            }
            if let Some(ref pwd) = opts.password {
                if !pwd.is_empty() {
                    fopts = fopts.with_aes_encryption(zip::AesMode::Aes256, pwd);
                }
            }
            writer
                .start_file(&arc_name, fopts)
                .map_err(|e| HyperError::Codec(e.to_string()))?;
            let mut file_read = first_read as u64;
            if first_read > 0 {
                writer.write_all(&buf[..first_read])?;
            }
            loop {
                cancel.check()?;
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&buf[..n])?;
                file_read += n as u64;
                crate::progress::emit_streaming_progress(
                    progress,
                    &mut last_emit,
                    "modify",
                    &arc_name,
                    done_entries,
                    total_entries,
                    done_bytes + file_read,
                    total_bytes,
                    start,
                );
            }
            done_entries += 1;
            done_bytes += item.size.max(file_read);
        }

        writer
            .finish()
            .map_err(|e| HyperError::Codec(format!("ZIP finish failed: {e}")))?;
        if let Some(cb) = progress {
            cb(ProgressEvent {
                stage: "modify".to_string(),
                current_item: String::new(),
                processed_entries: done_entries,
                total_entries: total_entries.max(1),
                processed_bytes: total_bytes,
                total_bytes,
                speed_bytes_per_sec: (total_bytes as f64)
                    / start.elapsed().as_secs_f64().max(0.001),
                percent: 100.0,
                current_volume: 0,
                total_volumes: 0,
            });
        }
    }

    tmp_file
        .persist(archive_path)
        .map_err(|e| HyperError::Io(e.error))?;
    Ok(())
}

use crate::formats::map_entry_path;

/// Rename a single file or directory entry (including children under a directory prefix) inside a `.zip`.
pub fn rename_zip_entry(
    archive_path: &Path,
    old_path: &str,
    new_path: &str,
    _opts: &CompressOptions,
    _passwords: &[String],
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    rename_zip_entries(
        archive_path,
        &[(old_path.to_string(), new_path.to_string())],
        cancel,
        progress,
    )
}

/// Rename and/or move multiple entries (or directory subtrees) inside a `.zip` in **one pass**.
///
/// All file payloads — including renamed/moved and AES-encrypted entries — are copied via raw
/// compressed-byte transfer (`raw_copy_file_rename` / `raw_copy_file`), so renaming or moving
/// entries in a multi-gigabyte archive never decompresses or recompresses a single file.
/// Target collisions and missing source entries are rejected before the original file is replaced.
pub fn rename_zip_entries(
    archive_path: &Path,
    mappings: &[(String, String)],
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    let rules: Vec<(String, String)> = mappings
        .iter()
        .map(|(o, n)| {
            (
                o.replace('\\', "/").trim_matches('/').to_string(),
                n.replace('\\', "/").trim_matches('/').to_string(),
            )
        })
        .filter(|(o, n)| !o.is_empty() && !n.is_empty() && o != n)
        .collect();
    if rules.is_empty() {
        return Ok(());
    }

    struct RawPlanItem {
        log_name: String,
        name_bytes: Vec<u8>,
        renamed_utf8: bool,
        comp_size: u64,
        uncomp_size: u64,
        lfh: [u8; 30],
        local_extra: Vec<u8>,
        cd_hdr: [u8; 46],
        cd_extra: Vec<u8>,
        comment: Vec<u8>,
    }

    let parent = archive_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp_file = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut header_file = File::open(archive_path)?;
        let mut reader = ZipArchive::new(File::open(archive_path)?)
            .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;
        let base_offset = reader.offset();
        let total = reader.len();
        let comment_bytes = reader.comment().to_vec();

        // Pass 1: plan target names, read raw local/central headers, validate collisions.
        let mut plan: Vec<RawPlanItem> = Vec::with_capacity(total);
        let mut final_names: HashSet<String> = HashSet::with_capacity(total);
        let mut matched_rules = vec![false; rules.len()];

        for i in 0..total {
            cancel.check()?;
            let (name_raw, is_dir, comp_size, uncomp_size, header_start, cd_start_pos, extra, cmt) = {
                let raw = reader
                    .by_index_raw(i)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                (
                    raw.name_raw().to_vec(),
                    raw.is_dir(),
                    raw.compressed_size(),
                    raw.size(),
                    raw.header_start(),
                    raw.central_header_start(),
                    raw.extra_data().unwrap_or(&[]).to_vec(),
                    raw.comment().as_bytes().to_vec(),
                )
            };

            let decoded = decode_filename(&name_raw, EncodingChoice::Auto, None).replace('\\', "/");
            let norm = decoded.trim_matches('/').to_string();
            let is_dir = is_dir || decoded.ends_with('/');
            let (target, renamed) = map_entry_path(&norm, &rules);
            if renamed {
                for (r_idx, (old, _)) in rules.iter().enumerate() {
                    if let Some(rest) = norm.strip_prefix(old.as_str()) {
                        if rest.is_empty() || rest.starts_with('/') {
                            matched_rules[r_idx] = true;
                        }
                    }
                }
            }
            let clean_target = target.trim_matches('/');
            if clean_target.is_empty() {
                return Err(HyperError::InvalidArgument(
                    "Renamed entry target cannot be empty".to_string(),
                ));
            }
            let target_entry_name = if is_dir {
                format!("{clean_target}/")
            } else {
                clean_target.to_string()
            };
            let key_lower = target_entry_name.to_ascii_lowercase();
            if !final_names.insert(key_lower) {
                return Err(HyperError::InvalidArgument(format!(
                    "Target path already exists or collides after rename/move: {target_entry_name}"
                )));
            }

            header_file.seek(SeekFrom::Start(base_offset + header_start))?;
            let mut lfh = [0u8; 30];
            header_file.read_exact(&mut lfh)?;
            if &lfh[0..4] != b"PK\x03\x04" {
                return Err(HyperError::CorruptedArchive(format!(
                    "Invalid local file header for entry: {norm}"
                )));
            }
            let l_name_len = u16::from_le_bytes([lfh[26], lfh[27]]) as u64;
            let l_extra_len = u16::from_le_bytes([lfh[28], lfh[29]]) as u64;
            let mut l_extra_full = vec![0u8; (l_name_len + l_extra_len) as usize];
            header_file.read_exact(&mut l_extra_full)?;
            let local_extra = l_extra_full[l_name_len as usize..].to_vec();

            header_file.seek(SeekFrom::Start(base_offset + cd_start_pos))?;
            let mut cd_hdr = [0u8; 46];
            header_file.read_exact(&mut cd_hdr)?;
            if &cd_hdr[0..4] != b"PK\x01\x02" {
                return Err(HyperError::CorruptedArchive(format!(
                    "Invalid central directory header for entry: {norm}"
                )));
            }

            let (name_bytes, renamed_utf8) = if renamed {
                (target_entry_name.as_bytes().to_vec(), true)
            } else {
                (name_raw, false)
            };
            let log_name = target_entry_name;
            plan.push(RawPlanItem {
                log_name,
                name_bytes,
                renamed_utf8,
                comp_size,
                uncomp_size,
                lfh,
                local_extra: strip_extra_field(&local_extra, 0x0001),
                cd_hdr,
                cd_extra: strip_extra_field(&extra, 0x0001),
                comment: cmt,
            });
        }

        for (idx, hit) in matched_rules.iter().enumerate() {
            if !hit {
                return Err(HyperError::InvalidArgument(format!(
                    "Entry not found in archive: {}",
                    rules[idx].0
                )));
            }
        }

        // Pass 2: raw-copy every local header + compressed payload verbatim and rebuild CD.
        let out = tmp_file.as_file_mut();
        let mut out_pos: u64 = 0;
        let mut cd_buf: Vec<u8> = Vec::new();
        let mut need_zip64 = false;
        let mut copy_buf = vec![0u8; 512 * 1024];
        let start = Instant::now();
        let mut last_emit: Option<Instant> = None;

        for (i, item) in plan.iter().enumerate() {
            cancel.check()?;
            let local_offset = out_pos;
            let mut l_extra = item.local_extra.clone();
            if item.uncomp_size >= u32::MAX as u64 || item.comp_size >= u32::MAX as u64 {
                l_extra =
                    with_zip64_extra(&l_extra, Some(item.uncomp_size), Some(item.comp_size), None)?;
            }
            if l_extra.len() > u16::MAX as usize || item.name_bytes.len() > u16::MAX as usize {
                return Err(HyperError::InvalidArgument(
                    "ZIP entry name or extra field too large".to_string(),
                ));
            }

            let mut lfh = item.lfh;
            // Clear bit 3 (data descriptor): we write exact CRC & sizes into the local header.
            let mut flags = u16::from_le_bytes([lfh[6], lfh[7]]) & !0x08;
            if item.renamed_utf8 {
                flags |= 0x0800;
            }
            lfh[6..8].copy_from_slice(&flags.to_le_bytes());
            let crc = u32::from_le_bytes([
                item.cd_hdr[16],
                item.cd_hdr[17],
                item.cd_hdr[18],
                item.cd_hdr[19],
            ]);
            lfh[14..18].copy_from_slice(&crc.to_le_bytes());
            let comp_u32 = if item.comp_size >= u32::MAX as u64 {
                u32::MAX
            } else {
                item.comp_size as u32
            };
            let uncomp_u32 = if item.uncomp_size >= u32::MAX as u64 {
                u32::MAX
            } else {
                item.uncomp_size as u32
            };
            lfh[18..22].copy_from_slice(&comp_u32.to_le_bytes());
            lfh[22..26].copy_from_slice(&uncomp_u32.to_le_bytes());
            lfh[26..28].copy_from_slice(&(item.name_bytes.len() as u16).to_le_bytes());
            lfh[28..30].copy_from_slice(&(l_extra.len() as u16).to_le_bytes());

            out.write_all(&lfh)?;
            out.write_all(&item.name_bytes)?;
            out.write_all(&l_extra)?;
            out_pos += (30 + item.name_bytes.len() + l_extra.len()) as u64;

            let mut copied = 0u64;
            {
                let mut raw = reader
                    .by_index_raw(i)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                while copied < item.comp_size {
                    let want = ((item.comp_size - copied) as usize).min(copy_buf.len());
                    let n = raw.read(&mut copy_buf[..want])?;
                    if n == 0 {
                        return Err(HyperError::CorruptedArchive(format!(
                            "Unexpected end of compressed data in entry: {}",
                            item.log_name
                        )));
                    }
                    out.write_all(&copy_buf[..n])?;
                    copied += n as u64;
                    out_pos += n as u64;
                }
            }

            // Build central directory record.
            if local_offset >= u32::MAX as u64
                || item.comp_size >= u32::MAX as u64
                || item.uncomp_size >= u32::MAX as u64
            {
                need_zip64 = true;
            }
            let cd_extra = with_zip64_extra(
                &item.cd_extra,
                if item.uncomp_size >= u32::MAX as u64 {
                    Some(item.uncomp_size)
                } else {
                    None
                },
                if item.comp_size >= u32::MAX as u64 {
                    Some(item.comp_size)
                } else {
                    None
                },
                if local_offset >= u32::MAX as u64 {
                    Some(local_offset)
                } else {
                    None
                },
            )?;
            let mut ch = item.cd_hdr;
            let cd_flags = flags;
            ch[8..10].copy_from_slice(&cd_flags.to_le_bytes());
            // Central directory layout: CRC32 is at [16..20] (offset 14..16 is DOS date).
            ch[16..20].copy_from_slice(&crc.to_le_bytes());
            ch[20..24].copy_from_slice(&comp_u32.to_le_bytes());
            ch[24..28].copy_from_slice(&uncomp_u32.to_le_bytes());
            ch[28..30].copy_from_slice(&(item.name_bytes.len() as u16).to_le_bytes());
            ch[30..32].copy_from_slice(&(cd_extra.len() as u16).to_le_bytes());
            ch[32..34].copy_from_slice(&(item.comment.len() as u16).to_le_bytes());
            ch[34..36].copy_from_slice(&0u16.to_le_bytes());
            let off_u32 = if local_offset >= u32::MAX as u64 {
                u32::MAX
            } else {
                local_offset as u32
            };
            ch[42..46].copy_from_slice(&off_u32.to_le_bytes());
            cd_buf.extend_from_slice(&ch);
            cd_buf.extend_from_slice(&item.name_bytes);
            cd_buf.extend_from_slice(&cd_extra);
            cd_buf.extend_from_slice(&item.comment);

            crate::progress::emit_streaming_progress(
                progress,
                &mut last_emit,
                "rename",
                &item.log_name,
                i + 1,
                total.max(1),
                (i + 1) as u64,
                total.max(1) as u64,
                start,
            );
        }

        let count = plan.len() as u64;
        let cd_start = out_pos;
        let cd_size = cd_buf.len() as u64;
        out.write_all(&cd_buf)?;
        out_pos += cd_size;

        if count >= u16::MAX as u64
            || cd_size >= u32::MAX as u64
            || cd_start >= u32::MAX as u64
            || need_zip64
        {
            let z64_off = out_pos;
            let mut z64 = Vec::with_capacity(56);
            z64.extend_from_slice(b"PK\x06\x06");
            z64.extend_from_slice(&44u64.to_le_bytes());
            z64.extend_from_slice(&45u16.to_le_bytes());
            z64.extend_from_slice(&45u16.to_le_bytes());
            z64.extend_from_slice(&0u32.to_le_bytes());
            z64.extend_from_slice(&0u32.to_le_bytes());
            z64.extend_from_slice(&count.to_le_bytes());
            z64.extend_from_slice(&count.to_le_bytes());
            z64.extend_from_slice(&cd_size.to_le_bytes());
            z64.extend_from_slice(&cd_start.to_le_bytes());
            out.write_all(&z64)?;

            let mut loc = Vec::with_capacity(20);
            loc.extend_from_slice(b"PK\x06\x07");
            loc.extend_from_slice(&0u32.to_le_bytes());
            loc.extend_from_slice(&z64_off.to_le_bytes());
            loc.extend_from_slice(&1u32.to_le_bytes());
            out.write_all(&loc)?;
        }

        let mut eocd = Vec::with_capacity(22 + comment_bytes.len());
        eocd.extend_from_slice(b"PK\x05\x06");
        eocd.extend_from_slice(&0u16.to_le_bytes());
        eocd.extend_from_slice(&0u16.to_le_bytes());
        let cnt16 = count.min(u16::MAX as u64) as u16;
        eocd.extend_from_slice(&cnt16.to_le_bytes());
        eocd.extend_from_slice(&cnt16.to_le_bytes());
        let cds32 = cd_size.min(u32::MAX as u64) as u32;
        let cdo32 = cd_start.min(u32::MAX as u64) as u32;
        eocd.extend_from_slice(&cds32.to_le_bytes());
        eocd.extend_from_slice(&cdo32.to_le_bytes());
        eocd.extend_from_slice(&(comment_bytes.len() as u16).to_le_bytes());
        eocd.extend_from_slice(&comment_bytes);
        out.write_all(&eocd)?;
        out.flush()?;
    }

    tmp_file
        .persist(archive_path)
        .map_err(|e| HyperError::Io(e.error))?;
    Ok(())
}

fn strip_extra_field(extra: &[u8], remove_id: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(extra.len());
    let mut pos = 0usize;
    while pos + 4 <= extra.len() {
        let id = u16::from_le_bytes([extra[pos], extra[pos + 1]]);
        let len = u16::from_le_bytes([extra[pos + 2], extra[pos + 3]]) as usize;
        if pos + 4 + len > extra.len() {
            break;
        }
        if id != remove_id {
            out.extend_from_slice(&extra[pos..pos + 4 + len]);
        }
        pos += 4 + len;
    }
    out
}

fn with_zip64_extra(
    base_extra: &[u8],
    uncomp: Option<u64>,
    comp: Option<u64>,
    local_offset: Option<u64>,
) -> HyperResult<Vec<u8>> {
    if uncomp.is_none() && comp.is_none() && local_offset.is_none() {
        return Ok(base_extra.to_vec());
    }
    let mut payload = Vec::with_capacity(24);
    for v in [uncomp, comp, local_offset].into_iter().flatten() {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    let len_u16: u16 = payload
        .len()
        .try_into()
        .map_err(|_| HyperError::InvalidArgument("Zip64 extra field too large".into()))?;
    let mut out = Vec::with_capacity(4 + payload.len() + base_extra.len());
    out.extend_from_slice(&0x0001u16.to_le_bytes());
    out.extend_from_slice(&len_u16.to_le_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(base_extra);
    Ok(out)
}
