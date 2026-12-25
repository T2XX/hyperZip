//! `hzip` — High-performance CLI for HyperZip  (PRD Section 4.6).
//!
//! Modern `ouch`-inspired ergonomics (`hzip a`, `hzip x`, `hzip l`, `hzip t`, `hzip d`,
//! `hzip hash`, `hzip par2`, `hzip repair`, `hzip split`, `hzip join`, `hzip vault`,
//! `hzip shell`, `hzip info`, `hzip bench`) with `--threads`, `--core-mode`, `--smart-store`,
//! and `--json` NDJSON streaming progress for seamless external automation.

mod bench;
mod cli;
mod commands;
mod util;

use anyhow::Result;
use clap::Parser;
use cli::args::Cli;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> Result<()> {
    let cli = Cli::parse();
    commands::run(cli)
}
