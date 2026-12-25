//! High-level unified facade (`HyperEngine`) orchestrating all formats,
//! Smart Store, Smart Extract, Security Shield, DPAPI Password Vault,
//! Split Volumes, and PAR2 Recovery Sets.

mod compress;
mod extract;
mod input;
mod modify;

pub use compress::CompressReport;
pub(crate) use input::normalize_entry_rel_path;
pub use input::{
    collect_input_files, collect_input_files_with_excludes, gather_candidate_passwords,
    load_gitignore_patterns, should_exclude_path,
};

/// Unified .0 engine facade.
pub struct HyperEngine;
