use super::layout::{build_msi_layout, CabLocator, CabSource, MsiContent};
use crate::error::{HyperError, HyperResult};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

fn read_cab_entry_from<R: Read + Seek>(
    cab: &mut cab::Cabinet<R>,
    entry_name: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let mut out = Vec::new();
    cab.read_file(entry_name)
        .map_err(|e| {
            HyperError::CorruptedArchive(format!("MSI CAB entry '{entry_name}' error: {e}"))
        })?
        .take(max_bytes as u64)
        .read_to_end(&mut out)?;
    Ok(out)
}

fn read_source_entry(
    path: &Path,
    source: &CabSource,
    entry_name: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    match &source.locator {
        CabLocator::Embedded(stream_path) => {
            let f = File::open(path)?;
            let mut comp = cfb::CompoundFile::open(f)
                .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;
            let stream = comp
                .open_stream(stream_path)
                .map_err(|e| HyperError::CorruptedArchive(format!("MSI CAB stream error: {e}")))?;
            let mut cab = cab::Cabinet::new(stream)
                .map_err(|e| HyperError::CorruptedArchive(format!("Invalid MSI CAB: {e}")))?;
            read_cab_entry_from(&mut cab, entry_name, max_bytes)
        }
        CabLocator::External(cab_path) => {
            let f = File::open(cab_path)?;
            let mut cab = cab::Cabinet::new(f).map_err(|e| {
                HyperError::CorruptedArchive(format!("Invalid external MSI CAB: {e}"))
            })?;
            read_cab_entry_from(&mut cab, entry_name, max_bytes)
        }
    }
}

pub fn try_read_msi_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Option<Vec<u8>>> {
    let Some(layout) = build_msi_layout(path) else {
        return Ok(None);
    };
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let found = layout.files.iter().find(|f| f.path == target).or_else(|| {
        layout
            .files
            .iter()
            .find(|f| f.path.eq_ignore_ascii_case(&target))
    });
    let Some(file) = found else {
        return Err(HyperError::InvalidArgument(format!(
            "MSI entry '{entry_path}' not found"
        )));
    };
    let bytes = match &file.content {
        Some(MsiContent::Cabinet { source, entry_name }) => {
            read_source_entry(path, &layout.sources[*source], entry_name, max_bytes)?
        }
        Some(MsiContent::Disk(disk_path)) => {
            let mut out = Vec::new();
            File::open(disk_path)?
                .take(max_bytes as u64)
                .read_to_end(&mut out)?;
            out
        }
        None => {
            return Err(HyperError::InvalidArgument(format!(
                "MSI payload for '{entry_path}' is not available in embedded or adjacent CABs"
            )))
        }
    };
    Ok(Some(bytes))
}
