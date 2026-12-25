use crate::util::format_bytes;
use anyhow::Result;
use hyperzip_core::split;
use hyperzip_core::split::VolumePreset;
use std::path::PathBuf;

pub(crate) fn run_split(
    file: PathBuf,
    size: String,
    remove_source: bool,
    json_mode: bool,
) -> Result<()> {
    let vol_bytes = VolumePreset::parse_size_str(&size)?;
    let vols = split::split_file(&file, vol_bytes, remove_source)?;
    if json_mode {
        println!("{}", serde_json::json!({"volumes": vols}));
    } else {
        println!("Created {} split volume(s):", vols.len());
        for v in &vols {
            println!("  {}", v.display());
        }
    }
    Ok(())
}

pub(crate) fn run_join(first_volume: PathBuf, output: PathBuf, json_mode: bool) -> Result<()> {
    let bytes = split::join_volumes(&first_volume, &output)?;
    if json_mode {
        println!("{}", serde_json::json!({"output": output, "bytes": bytes}));
    } else {
        println!(
            "Joined volumes into {} ({})",
            output.display(),
            format_bytes(bytes)
        );
    }
    Ok(())
}
