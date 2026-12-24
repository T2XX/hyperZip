//! HyperZip shared library.
//!
//! Exposes reusable primitives used by the egui desktop application (`src/main.rs`).

pub mod filter;

pub use filter::{CompiledFilter, EntryTypeFilter, FilterOptions};
