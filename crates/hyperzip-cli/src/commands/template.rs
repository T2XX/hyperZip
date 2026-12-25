use crate::cli::args::TemplateCmd;
use anyhow::{bail, Context, Result};
use hyperzip_core::config::{CompressTemplate, HyperConfig};
use hyperzip_core::split::VolumePreset;
use hyperzip_core::types::{ArchiveFormat, CodecChoice};
use std::path::Path;

pub(crate) fn run(action: TemplateCmd, json_mode: bool) -> Result<()> {
    let mut cfg = HyperConfig::load();
    match action {
        TemplateCmd::List => {
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&cfg.compress_templates)?);
            } else if cfg.compress_templates.is_empty() {
                println!("No saved compression templates.");
            } else {
                for t in &cfg.compress_templates {
                    println!(
                        "{}  [{} / {:?}]  excludes={}  gitignore={}",
                        t.name,
                        t.format.default_extension(),
                        t.preset,
                        t.exclude_patterns.join(","),
                        t.respect_gitignore
                    );
                }
            }
        }
        TemplateCmd::Save {
            name,
            format,
            preset,
            level,
            split,
            smart_store,
            encrypt_headers,
            privacy,
            exclude,
            gitignore,
        } => {
            let fmt = ArchiveFormat::from_path_extension(Path::new(&format!("a.{format}")))
                .with_context(|| format!("Unsupported format: {format}"))?;
            if !fmt.is_writable() {
                bail!("Format is read-only: {}", fmt.display_name());
            }
            let split_volume_size = match split {
                Some(ref s) => Some(VolumePreset::parse_size_str(s)?),
                None => None,
            };
            let tpl = CompressTemplate {
                name: name.clone(),
                format: fmt,
                preset: preset.into(),
                codec: CodecChoice::Auto,
                level,
                split_volume_size,
                smart_store,
                solid_type_cluster: true,
                encrypt_headers,
                privacy_mode: privacy,
                exclude_patterns: exclude,
                respect_gitignore: gitignore,
            };
            cfg.upsert_template(tpl.clone());
            cfg.save()?;
            if json_mode {
                println!("{}", serde_json::json!({"saved": tpl}));
            } else {
                println!("Saved compression template '{name}'.");
            }
        }
        TemplateCmd::Remove { name } => {
            let removed = cfg.remove_template(&name);
            if removed {
                cfg.save()?;
            }
            if json_mode {
                println!("{}", serde_json::json!({"removed": removed, "name": name}));
            } else if removed {
                println!("Removed template '{name}'.");
            } else {
                println!("Template '{name}' not found.");
            }
        }
    }
    Ok(())
}
