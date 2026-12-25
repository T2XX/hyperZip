use super::md5::md5_bytes;
use crate::error::HyperResult;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub(super) const PKT_MAGIC: &[u8; 8] = b"PAR2\0PKT";
pub(super) const TYPE_MAIN: &[u8; 16] = b"PAR 2.0\0Main\0\0\0\0";
pub(super) const TYPE_FILEDESC: &[u8; 16] = b"PAR 2.0\0FileDesc";
pub(super) const TYPE_IFSC: &[u8; 16] = b"PAR 2.0\0IFSC\0\0\0\0";
pub(super) const TYPE_RECV: &[u8; 16] = b"PAR 2.0\0RecvSlic";
const TYPE_CREATOR: &[u8; 16] = b"PAR 2.0\0Creator\0";
const CREATOR_TEXT: &str = "HyperZip";
/// Maximum number of input slices supported by the PAR2 constant sequence.
pub(super) const MAX_INPUT_SLICES: usize = 32768;
pub(super) const MAX_RECOVERY_SLICES: usize = 65535;
/// Upper bound of recovery data held in memory per matrix pass.
pub(super) const RECOVERY_BATCH_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn build_packet(set_id: &[u8; 16], ptype: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let len = 64 + body.len();
    let mut v = Vec::with_capacity(len);
    v.extend_from_slice(PKT_MAGIC);
    v.extend_from_slice(&(len as u64).to_le_bytes());
    v.extend_from_slice(&[0u8; 16]);
    v.extend_from_slice(set_id);
    v.extend_from_slice(ptype);
    v.extend_from_slice(body);
    let digest = md5_bytes(&v[32..]);
    v[16..32].copy_from_slice(&digest);
    v
}

pub(super) fn pad4(mut bytes: Vec<u8>) -> Vec<u8> {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
}

pub(super) fn creator_packet(set_id: &[u8; 16]) -> Vec<u8> {
    build_packet(
        set_id,
        TYPE_CREATOR,
        &pad4(CREATOR_TEXT.as_bytes().to_vec()),
    )
}

pub(super) fn write_packets(path: &Path, packets: &[Vec<u8>]) -> HyperResult<()> {
    let file = File::create(path)?;
    let mut w = BufWriter::with_capacity(256 * 1024, file);
    for p in packets {
        w.write_all(p)?;
    }
    w.flush()?;
    Ok(())
}
