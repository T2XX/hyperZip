//! Criterion performance benchmark suite for HyperZip  (PRD Section 6.1).

use criterion::{criterion_group, criterion_main, Criterion};
use hyperzip_core::hash;
use hyperzip_core::smart::should_smart_store;
use hyperzip_core::types::{CancelToken, CompressOptions, CompressionPreset, ExtractOptions};
use hyperzip_core::HyperEngine;
use std::path::Path;

fn bench_blake3_vs_sha256(c: &mut Criterion) {
    let data = vec![0x5Au8; 4 * 1024 * 1024]; // 4 MiB
    c.bench_function("hash_bundle_4mb_blake3_sha256_crc32", |b| {
        b.iter(|| hash::compute_bytes_hashes(&data))
    });
}

fn bench_parallel_zip_extract(c: &mut Criterion) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let body = "HyperZip  Benchmark File Content!\n".repeat(100);
    for i in 0..300 {
        std::fs::write(src.join(format!("f_{i:04}.txt")), &body).unwrap();
    }
    let zip_path = tmp.path().join("bench.zip");
    let cancel = CancelToken::new();
    HyperEngine::compress(
        &zip_path,
        &[src],
        &CompressOptions {
            preset: CompressionPreset::Fast,
            ..Default::default()
        },
        &cancel,
        None,
    )
    .unwrap();

    c.bench_function("zip_parallel_mmap_extract_300_files", |b| {
        b.iter(|| {
            let out = tempfile::tempdir().unwrap();
            HyperEngine::extract(
                &zip_path,
                out.path(),
                &ExtractOptions::default(),
                &cancel,
                None,
            )
            .unwrap()
        })
    });
}

fn bench_smart_store_probe(c: &mut Criterion) {
    let sample = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    c.bench_function("smart_store_magic_check", |b| {
        b.iter(|| should_smart_store(Path::new("asset.dat"), Some(&sample)))
    });
}

criterion_group!(
    benches,
    bench_blake3_vs_sha256,
    bench_parallel_zip_extract,
    bench_smart_store_probe
);
criterion_main!(benches);
