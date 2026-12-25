//! Exact Windows Installer layout reconstruction from File / Directory / Component tables.

mod extract;
mod layout;
mod list;
#[cfg(windows)]
mod native_fdi;
#[cfg(windows)]
mod native_msi;
mod read;
mod tables;

pub use extract::try_extract_msi;
pub use list::try_list_msi;
pub use read::try_read_msi_entry_bytes;

#[cfg(test)]
mod tests;
