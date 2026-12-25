use super::layout::{
    build_msi_layout, selected_path, CabLocator, CabSource, MsiContent, PreparedTarget,
};
#[cfg(windows)]
use super::native_fdi::run_fdi_pass;
use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    CancelToken, CorruptEntryReport, ExtractOptions, ExtractReport, OverwritePolicy,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub fn try_extract_msi(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<Option<ExtractReport>> {
    let Some(layout) = build_msi_layout(path) else {
        return Ok(None);
    };
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = Arc::new(ZipBombGuard::new(opts.security.clone()));
    let policy = OverwritePolicy::from_options(opts);

    let mut report = ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files: 0,
        extracted_dirs: 0,
        total_bytes: 0,
        skipped_corrupt: Vec::new(),
        warnings: Vec::new(),
        elapsed_ms: 0,
        smart_subfolder_created: false,
        skipped_existing: 0,
    };

    for dir in &layout.dirs {
        cancel.check()?;
        if !selected_path(dir, &selected) {
            continue;
        }
        let out_dir = sanitize_archive_path(dir, dest_root, &opts.security)?;
        std::fs::create_dir_all(&out_dir)?;
        report.extracted_dirs += 1;
    }

    let mut by_source: BTreeMap<usize, Vec<PreparedTarget>> = BTreeMap::new();
    for file in &layout.files {
        cancel.check()?;
        if !selected_path(&file.path, &selected) {
            continue;
        }
        match &file.content {
            Some(MsiContent::Disk(disk_path)) => {
                let desired = sanitize_archive_path(&file.path, dest_root, &opts.security)?;
                guard.check_entry_header(&file.path, 0, file.size)?;
                let Some(out_path) = policy.resolve(&desired) else {
                    report.skipped_existing += 1;
                    continue;
                };
                let mut src = File::open(disk_path)?;
                let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, file.size)?;
                let written = std::io::copy(&mut src, &mut out)?;
                out.flush()?;
                guard.record_written_bytes(&file.path, written, written, 0)?;
                report.extracted_files += 1;
                report.total_bytes += written;
            }
            Some(MsiContent::Cabinet { source, entry_name }) => {
                let desired = sanitize_archive_path(&file.path, dest_root, &opts.security)?;
                guard.check_entry_header(&file.path, 0, file.size)?;
                let Some(out_path) = policy.resolve(&desired) else {
                    report.skipped_existing += 1;
                    continue;
                };
                by_source.entry(*source).or_default().push(PreparedTarget {
                    label: file.path.clone(),
                    out_path,
                    cab_entry_name: entry_name.clone(),
                    size: file.size,
                });
            }
            None => {
                report.warnings.push(format!(
                    "MSI payload for '{}' was not found in embedded or adjacent CABs",
                    file.path
                ));
                report.skipped_corrupt.push(CorruptEntryReport {
                    entry_path: file.path.clone(),
                    reason: "Payload CAB not available".to_string(),
                    offset: None,
                });
            }
        }
    }

    let temp_cabs = tempfile::tempdir()?;
    let mut materialized_embedded: HashMap<usize, PathBuf> = HashMap::new();

    for (source_idx, prepared) in &by_source {
        cancel.check()?;
        let source = &layout.sources[*source_idx];
        let mut completed = vec![false; prepared.len()];

        let cab_disk_path = match &source.locator {
            CabLocator::External(p) => {
                if p.is_file() {
                    Some(p.clone())
                } else {
                    None
                }
            }
            CabLocator::Embedded(stream_path) => {
                if let Some(existing) = materialized_embedded.get(source_idx) {
                    Some(existing.clone())
                } else {
                    let out_cab = temp_cabs.path().join(&source.disk_name);
                    if let Some(parent) = out_cab.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let copy_res = (|| -> HyperResult<()> {
                        let f = File::open(path)?;
                        let mut comp = cfb::CompoundFile::open(f).map_err(|e| {
                            HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}"))
                        })?;
                        let mut stream = comp.open_stream(stream_path).map_err(|e| {
                            HyperError::CorruptedArchive(format!("MSI CAB stream error: {e}"))
                        })?;
                        let mut dst = File::create(&out_cab)?;
                        std::io::copy(&mut stream, &mut dst)?;
                        dst.flush()?;
                        Ok(())
                    })();
                    match copy_res {
                        Ok(()) => {
                            materialized_embedded.insert(*source_idx, out_cab.clone());
                            Some(out_cab)
                        }
                        Err(_) => None,
                    }
                }
            }
        };

        #[cfg(windows)]
        if let Some(cab_path) = &cab_disk_path {
            run_fdi_pass(cab_path, prepared, &guard, cancel, &mut completed);
        }

        // Copy duplicate mappings of the same CAB file after its primary output was produced.
        let mut primary_for_cab: HashMap<String, usize> = HashMap::new();
        for (idx, item) in prepared.iter().enumerate() {
            let key = item.cab_entry_name.to_ascii_lowercase();
            if let Some(&primary_idx) = primary_for_cab.get(&key) {
                if completed[primary_idx] && !completed[idx] {
                    cancel.check()?;
                    if let Some(parent) = item.out_path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    if let Ok(n) = std::fs::copy(&prepared[primary_idx].out_path, &item.out_path) {
                        guard.record_written_bytes(&item.label, n, n, 0)?;
                        completed[idx] = true;
                    }
                }
            } else {
                primary_for_cab.insert(key, idx);
            }
        }

        for idx in 0..prepared.len() {
            if completed[idx] {
                continue;
            }
            cancel.check()?;
            let item = &prepared[idx];
            let result = fallback_cab_file(path, source, item, &guard);
            match result {
                Ok(_) => completed[idx] = true,
                Err(e) => {
                    let _ = std::fs::remove_file(&item.out_path);
                    report
                        .warnings
                        .push(format!("Failed to extract MSI file '{}': {e}", item.label));
                    report.skipped_corrupt.push(CorruptEntryReport {
                        entry_path: item.label.clone(),
                        reason: e.to_string(),
                        offset: None,
                    });
                }
            }
        }

        for (idx, item) in prepared.iter().enumerate() {
            if completed[idx] {
                let actual = std::fs::metadata(&item.out_path)
                    .map(|m| m.len())
                    .unwrap_or(item.size);
                report.extracted_files += 1;
                report.total_bytes += actual;
            }
        }
    }

    report.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(Some(report))
}

fn fallback_cab_file(
    msi_path: &Path,
    source: &CabSource,
    item: &PreparedTarget,
    guard: &Arc<ZipBombGuard>,
) -> HyperResult<()> {
    let mut data = Vec::new();
    match &source.locator {
        CabLocator::Embedded(stream_path) => {
            let f = File::open(msi_path)?;
            let mut comp = cfb::CompoundFile::open(f)
                .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;
            let stream = comp.open_stream(stream_path)?;
            let mut cab = cab::Cabinet::new(stream)
                .map_err(|e| HyperError::CorruptedArchive(format!("Invalid MSI CAB: {e}")))?;
            cab.read_file(&item.cab_entry_name)
                .map_err(|e| {
                    HyperError::CorruptedArchive(format!(
                        "MSI CAB entry '{}' error: {e}",
                        item.cab_entry_name
                    ))
                })?
                .read_to_end(&mut data)?;
        }
        CabLocator::External(cab_path) => {
            let f = File::open(cab_path)?;
            let mut cab = cab::Cabinet::new(f).map_err(|e| {
                HyperError::CorruptedArchive(format!("Invalid external MSI CAB: {e}"))
            })?;
            cab.read_file(&item.cab_entry_name)
                .map_err(|e| {
                    HyperError::CorruptedArchive(format!(
                        "MSI CAB entry '{}' error: {e}",
                        item.cab_entry_name
                    ))
                })?
                .read_to_end(&mut data)?;
        }
    }
    if let Some(parent) = item.out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = hyperzip_win::fs_io::create_preallocated_file(&item.out_path, data.len() as u64)?;
    out.write_all(&data)?;
    out.flush()?;
    guard.record_written_bytes(&item.label, data.len() as u64, data.len() as u64, 0)?;
    Ok(())
}
