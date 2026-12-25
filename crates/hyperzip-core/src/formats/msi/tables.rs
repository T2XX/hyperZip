#[cfg(windows)]
use super::native_msi;
use std::path::Path;

pub(super) struct MsiTableRows {
    pub(super) files: Vec<Vec<String>>,
    pub(super) directories: Vec<Vec<String>>,
    pub(super) components: Vec<Vec<String>>,
    pub(super) media: Vec<(u64, u64, String)>,
}

#[cfg(not(windows))]
pub(super) fn read_msi_table_rows(_path: &Path) -> Option<MsiTableRows> {
    None
}

#[cfg(windows)]
pub(super) fn read_msi_table_rows(path: &Path) -> Option<MsiTableRows> {
    native_msi::read_tables(path)
}
