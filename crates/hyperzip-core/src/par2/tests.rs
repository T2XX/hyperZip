use super::gf::{gf_inv, gf_mul, gf_tables, input_constants};
use super::md5::{md5_bytes, Md5};
use super::{create_par2, repair_par2, verify_par2, Par2CreateOptions};
use crate::types::CancelToken;

#[test]
fn md5_known_vectors() {
    assert_eq!(
        hex::encode(md5_bytes(b"")),
        "d41d8cd98f00b204e9800998ecf8427e"
    );
    assert_eq!(
        hex::encode(md5_bytes(b"abc")),
        "900150983cd24fb0d6963f7d28e17f72"
    );
    assert_eq!(
        hex::encode(md5_bytes(b"The quick brown fox jumps over the lazy dog")),
        "9e107d9d372bb6826bd81d3542a419d6"
    );
    // Streaming update across buffer boundaries.
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
    let mut h = Md5::new();
    for chunk in data.chunks(37) {
        h.update(chunk);
    }
    assert_eq!(h.finalize(), md5_bytes(&data));
}

#[test]
fn gf_constants_match_spec_sequence() {
    let c = input_constants(11);
    assert_eq!(
        c,
        vec![2, 4, 16, 128, 256, 2048, 8192, 16384, 4107, 32856, 17132]
    );
    let t = gf_tables();
    for a in [1u16, 2, 3, 12345, 65535] {
        assert_eq!(gf_mul(a, gf_inv(a, t), t), 1);
    }
}

#[test]
fn par2_create_verify_repair_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let f1 = src.join("alpha.bin");
    let f2 = src.join("beta.txt");
    let data1: Vec<u8> = (0..50_000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
        .collect();
    let data2 = b"hello par2 world ".repeat(500);
    std::fs::write(&f1, &data1).unwrap();
    std::fs::write(&f2, &data2).unwrap();

    let par2_index = dir.path().join("set.par2");
    let opts = Par2CreateOptions {
        redundancy_percent: 100,
        block_count: Some(20),
        ..Default::default()
    };
    let created = create_par2(
        &[f1.clone(), f2.clone()],
        &par2_index,
        &opts,
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert!(created.index_path.exists());
    assert!(!created.volume_paths.is_empty());
    assert_eq!(created.total_slices, 21);
    assert!(created.volume_paths.len() >= 2);

    let v = verify_par2(&par2_index).unwrap();
    assert!(v.complete);
    assert!(v.repairable);
    assert_eq!(v.files.len(), 2);

    // Delete one file entirely and corrupt the other, plus delete a volume file.
    std::fs::remove_file(&f1).unwrap();
    let mut damaged = data2.clone();
    damaged[100..300].fill(0xFF);
    std::fs::write(&f2, &damaged).unwrap();
    // Remove the first volume (keep remaining recovery slices).
    std::fs::remove_file(&created.volume_paths[0]).unwrap();

    let v2 = verify_par2(&par2_index).unwrap();
    assert!(!v2.complete);
    assert!(v2.missing_slices > 0);
    assert!(v2.repairable);

    let repair = repair_par2(&par2_index, None, &CancelToken::new(), None).unwrap();
    assert!(!repair.already_complete);
    assert_eq!(repair.repaired_files, 2);
    assert_eq!(std::fs::read(&f1).unwrap(), data1);
    assert_eq!(std::fs::read(&f2).unwrap(), data2);
    assert!(!repair.backups.is_empty());

    let v3 = verify_par2(&par2_index).unwrap();
    assert!(v3.complete);
}
