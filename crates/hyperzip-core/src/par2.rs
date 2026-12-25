//! PAR2 (Parity Volume Set 2.0) creation, verification and repair.
//!
//! Implements the PAR 2.0 specification (parchive / MultiPar compatible):
//! - Main / FileDesc / IFSC / Recovery Slice / Creator packets
//! - Reed-Solomon over GF(2^16) with polynomial `0x1100B`
//! - `.par2` index file + exponential `.volXX+YY.par2` parity volumes
//! - Verification of existing data files and in-place / redirected repair
//!
//! MD5 is implemented locally so no extra dependency is required.

mod create;
mod gf;
mod md5;
mod packet;
mod parse;
mod repair;
mod verify;

pub use create::{create_par2, Par2CreateOptions, Par2CreateReport, Par2CreatedFile};
pub use parse::{default_par2_path, has_par2_set};
pub use repair::{repair_par2, Par2RepairReport, Par2RestoredFile};
pub use verify::{verify_par2, Par2VerifyFile, Par2VerifyReport};

#[cfg(test)]
mod tests;
