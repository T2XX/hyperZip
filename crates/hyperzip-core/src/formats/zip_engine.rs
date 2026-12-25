//! High-performance `.zip` engine:
//! - Full R/W support (Store, Deflate via zlib-rs SIMD, Zstd, BZip2)
//! - AES-256 encryption & archive comments
//! - Custom `memmap2` + Rayon Central Directory parallel extractor (4x-8x small-file speedup)
//! - Large zstd files compressed chunk-parallel on a Rayon pool (independent standard frames)
//! - In-place archive add/delete/update
//! - Raw `PK\x03\x04` local header salvager for damaged ZIP recovery

use crate::encoding::{decode_filename, detect_filenames_encoding, EncodingChoice};
use crate::error::{HyperError, HyperResult};
use crate::health::emit_health_progress;
use crate::scheduler::build_hybrid_thread_pool;
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::smart::{should_smart_store, InputFile};
use crate::split::MultiVolumeReader;
use crate::types::{
    auto_rename_path_avoiding, ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CodecChoice,
    CompressOptions, CompressionPreset, CorruptEntryReport, ExtractOptions, ExtractReport,
    FaultPolicy, OverwritePolicy, ProgressCallback, ProgressEvent, RepairReport, TestReport,
};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Read a file or directory's local modification timestamp as a `zip::DateTime`.
/// Standard ZIP DOS timestamps store local time (1980–2107, 2-second granularity).
/// Falls back to `zip::DateTime::default()` if metadata is unavailable or invalid.
fn fs_modified_to_zip_datetime(path: &Path) -> zip::DateTime {
    let Ok(meta) = std::fs::metadata(path) else {
        return zip::DateTime::default();
    };
    let Ok(sys_time) = meta.modified() else {
        return zip::DateTime::default();
    };
    let local_dt: chrono::DateTime<chrono::Local> = sys_time.into();
    let naive = local_dt.naive_local();
    use chrono::{Datelike, Timelike};
    let year = naive.year().clamp(1980, 2107) as u16;
    zip::DateTime::from_date_and_time(
        year,
        naive.month() as u8,
        naive.day() as u8,
        naive.hour() as u8,
        naive.minute() as u8,
        naive.second() as u8,
    )
    .unwrap_or_else(|_| zip::DateTime::default())
}

/// Resolve ZIP compression method & level from `CompressOptions` + optional in-memory Smart Store sample.
/// Using an already-read sample avoids opening and reading every file twice on disk.
fn resolve_zip_method(
    opts: &CompressOptions,
    file_path: &Path,
    sample: Option<&[u8]>,
) -> (CompressionMethod, Option<i64>) {
    if opts.codec == CodecChoice::Store {
        return (CompressionMethod::Stored, None);
    }
    if opts.smart_store && should_smart_store(file_path, sample) {
        return (CompressionMethod::Stored, None);
    }

    match opts.codec {
        CodecChoice::Store => (CompressionMethod::Stored, None),
        CodecChoice::Deflate => (
            CompressionMethod::Deflated,
            Some(opts.level.unwrap_or(6) as i64),
        ),
        CodecChoice::Zstd => (
            CompressionMethod::Zstd,
            Some(opts.level.unwrap_or(9) as i64),
        ),
        CodecChoice::BZip2 => (
            CompressionMethod::Bzip2,
            Some(opts.level.unwrap_or(6) as i64),
        ),
        CodecChoice::Auto | CodecChoice::Lzma2 | CodecChoice::Lzma | CodecChoice::Ppmd => {
            match opts.preset {
                CompressionPreset::Fast => (
                    CompressionMethod::Deflated,
                    Some(opts.level.unwrap_or(1) as i64),
                ),
                CompressionPreset::Balanced => (
                    CompressionMethod::Deflated,
                    Some(opts.level.unwrap_or(6) as i64),
                ),
                CompressionPreset::Ultra => (
                    CompressionMethod::Deflated,
                    Some(opts.level.unwrap_or(9) as i64),
                ),
                CompressionPreset::Custom => (
                    CompressionMethod::Deflated,
                    Some(opts.level.unwrap_or(6) as i64),
                ),
            }
        }
    }
}

pub(crate) mod create;
mod extract;
mod list;
mod modify;
mod salvage;
mod verify;

pub use create::create_zip;
pub use extract::{extract_zip, read_zip_entry_bytes};
pub use list::list_zip;
pub use modify::{
    modify_zip, rename_zip_entries, rename_zip_entry, set_zip_comment, set_zip_comment_in_place,
};
pub use salvage::salvage_damaged_zip;
pub use verify::test_zip;

#[cfg(test)]
mod tests {
    use super::*;
    use create::{write_mt_zstd_stream, ZipStreamWriter};
    use tempfile::tempdir;

    #[test]
    fn mt_zstd_stream_layout_is_valid_lfh_and_cd() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("dbg.bin");
        let data: Vec<u8> = (0..17 * 1024 * 1024usize)
            .map(|i| ((i as u64).wrapping_mul(6364136223846793005) >> 33) as u8)
            .collect();
        std::fs::write(&src, &data).unwrap();
        let item = InputFile {
            disk_path: src,
            archive_path: "dbg.bin".to_string(),
            size: data.len() as u64,
            is_dir: false,
        };
        let out_path = dir.path().join("stream_out.zip");
        {
            let f = File::create(&out_path).unwrap();
            let mut w = ZipStreamWriter::new(BufWriter::with_capacity(65536, f));
            write_mt_zstd_stream(
                &mut w,
                &item,
                "dbg.bin",
                15,
                4,
                hyperzip_win::cpu::CoreMode::All,
                false,
                &CancelToken::new(),
                None,
                Instant::now(),
                1,
                1,
                0,
                data.len() as u64,
            )
            .unwrap();
            w.finish().unwrap();
        }
        let bytes = std::fs::read(&out_path).unwrap();
        // Structural check: local header name must be the archive name, followed
        // immediately by the first zstd frame magic (28 b5 2f fd).
        assert_eq!(&bytes[30..37], b"dbg.bin", "LFH name corrupted");
        assert_eq!(
            &bytes[37..41],
            &[0x28, 0xb5, 0x2f, 0xfd],
            "data not at data_start"
        );
        // EOCD cd_size must cover the full central directory (46 fields + name).
        let eocd_at = bytes.len() - 22;
        let cd_size = u32::from_le_bytes(bytes[eocd_at + 12..eocd_at + 16].try_into().unwrap());
        assert_eq!(cd_size as usize, 46 + 7, "EOCD cd_size wrong");

        // Full roundtrip verification via the normal extractor (relaxed ratio cap
        // because the periodic test pattern compresses above the default 100x guard).
        let dest = dir.path().join("out");
        let mut ex_opts = ExtractOptions::default();
        ex_opts.security.max_compression_ratio = 1_000_000.0;
        extract_zip(&out_path, &dest, &ex_opts, &[], &CancelToken::new(), None).unwrap();
        assert_eq!(std::fs::read(dest.join("dbg.bin")).unwrap(), data);
    }

    #[test]
    fn zip_stream_writer_handles_zip64_entry_count_and_comments() {
        let mut w = ZipStreamWriter::new(Cursor::new(Vec::new()));
        w.set_comment("hzip test comment");
        let raw = b"hello";
        let crc = crc32fast::hash(raw);
        for i in 0..65_540u32 {
            w.write_raw_entry(
                &format!("f{i}.bin"),
                0,
                10,
                0,
                0,
                crc,
                raw,
                raw.len() as u64,
            )
            .unwrap();
        }
        let cur = w.finish().unwrap();
        let bytes = cur.into_inner();
        let mut za = ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(za.len(), 65_540);
        assert_eq!(za.comment().to_vec(), b"hzip test comment");
        let mut entry = za.by_name("f65539.bin").unwrap();
        assert_eq!(entry.size(), 5);
        let mut s = String::new();
        std::io::Read::read_to_string(&mut entry, &mut s).unwrap();
        assert_eq!(s, "hello");
    }

    #[test]
    fn test_zip_skips_entries_above_limit() {
        let dir = tempdir().unwrap();
        let small = dir.path().join("small.txt");
        std::fs::write(&small, b"hello").unwrap();
        let big = dir.path().join("big.bin");
        std::fs::write(&big, vec![7u8; 4096]).unwrap();
        let files = vec![
            InputFile {
                disk_path: small,
                archive_path: "small.txt".to_string(),
                size: 5,
                is_dir: false,
            },
            InputFile {
                disk_path: big,
                archive_path: "big.bin".to_string(),
                size: 4096,
                is_dir: false,
            },
        ];
        let out = dir.path().join("out.zip");
        create_zip(
            &out,
            &files,
            &CompressOptions::default(),
            &CancelToken::new(),
            None,
        )
        .unwrap();

        let opts = ExtractOptions::default();
        let full = test_zip(&out, &opts, &[], &CancelToken::new(), None, None, None).unwrap();
        assert_eq!(full.checked_entries, 2);
        assert_eq!(full.skipped_entries, 0);

        let small_only = test_zip(
            &out,
            &opts,
            &[],
            &CancelToken::new(),
            Some(1024),
            None,
            None,
        )
        .unwrap();
        assert_eq!(small_only.checked_entries, 1);
        assert_eq!(small_only.skipped_entries, 1);
        assert!(small_only.ok);

        // Total-budget cap: after the first verified entry the remainder is skipped.
        let budget = test_zip(&out, &opts, &[], &CancelToken::new(), None, Some(1), None).unwrap();
        assert_eq!(budget.checked_entries, 1);
        assert_eq!(budget.skipped_entries, 1);
        assert!(budget.ok);
    }

    #[test]
    fn mt_zstd_large_file_roundtrip_matches_source_bytes() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("big_mt.bin");
        // 17 MiB (> LARGE_FILE_MT_ZSTD_MIN_BYTES) of pseudo-random data.
        let data: Vec<u8> = (0..17 * 1024 * 1024usize)
            .map(|i| ((i as u64).wrapping_mul(6364136223846793005) >> 33) as u8)
            .collect();
        std::fs::write(&src, &data).unwrap();
        let files = vec![InputFile {
            disk_path: src.clone(),
            archive_path: "big_mt.bin".to_string(),
            size: data.len() as u64,
            is_dir: false,
        }];

        let opts = CompressOptions {
            codec: CodecChoice::Zstd,
            level: Some(7),
            threads: Some(4),
            ..Default::default()
        };
        let out = dir.path().join("out.zip");
        create_zip(&out, &files, &opts, &CancelToken::new(), None).unwrap();

        let (_, entries) = list_zip(&out, EncodingChoice::Auto).unwrap();
        assert_eq!(entries.len(), 1);
        let got = read_zip_entry_bytes(&out, entries[0].index, &[], usize::MAX).unwrap();
        assert_eq!(got.len(), data.len());
        assert_eq!(got, data);
    }

    #[test]
    fn mt_deflate_large_file_roundtrip_matches_source_bytes() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("big_mt_deflate.txt");
        // 17 MiB (> 16 MiB cutoff) of compressible text spanning 5 chunks.
        let mut data = Vec::with_capacity(17 * 1024 * 1024 + 64);
        let mut i = 0usize;
        while data.len() < 17 * 1024 * 1024 {
            data.extend_from_slice(format!("hyperzip-mt-deflate-line-{i:08x}\n").as_bytes());
            i += 1;
        }
        std::fs::write(&src, &data).unwrap();
        let files = vec![InputFile {
            disk_path: src.clone(),
            archive_path: "big_mt_deflate.txt".to_string(),
            size: data.len() as u64,
            is_dir: false,
        }];

        let opts = CompressOptions {
            codec: CodecChoice::Deflate,
            level: Some(6),
            threads: Some(4),
            ..Default::default()
        };
        let out = dir.path().join("out_mt_deflate.zip");
        create_zip(&out, &files, &opts, &CancelToken::new(), None).unwrap();

        let (_, entries) = list_zip(&out, EncodingChoice::Auto).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].compressed_size < data.len() as u64 / 4);
        let got = read_zip_entry_bytes(&out, entries[0].index, &[], usize::MAX).unwrap();
        assert_eq!(got.len(), data.len());
        assert_eq!(got, data);
    }

    #[test]
    fn create_zip_preserves_modified_timestamp_unless_privacy_mode() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let mut files = Vec::new();
        for i in 0..5 {
            let p = src_dir.join(format!("file_{i}.txt"));
            std::fs::write(&p, format!("hello world {i}")).unwrap();
            let size = std::fs::metadata(&p).unwrap().len();
            files.push(InputFile {
                disk_path: p,
                archive_path: format!("src/file_{i}.txt"),
                size,
                is_dir: false,
            });
        }
        files.insert(
            0,
            InputFile {
                disk_path: src_dir.clone(),
                archive_path: "src".to_string(),
                size: 0,
                is_dir: true,
            },
        );

        let expected = fs_modified_to_zip_datetime(&files[1].disk_path);
        let expected_str = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            expected.year(),
            expected.month(),
            expected.day(),
            expected.hour(),
            expected.minute(),
            expected.second()
        );
        assert_ne!(expected_str, "1980-01-01 00:00:00");

        let out_normal = dir.path().join("normal.zip");
        let opts = CompressOptions::default();
        create_zip(&out_normal, &files, &opts, &CancelToken::new(), None).unwrap();
        let (_, entries) = list_zip(&out_normal, EncodingChoice::Auto).unwrap();
        for e in &entries {
            assert_ne!(
                e.modified.as_deref(),
                Some("1980-01-01 00:00:00"),
                "entry {} lost its modified timestamp",
                e.path
            );
        }

        let out_private = dir.path().join("private.zip");
        let priv_opts = CompressOptions {
            privacy_mode: true,
            ..Default::default()
        };
        create_zip(&out_private, &files, &priv_opts, &CancelToken::new(), None).unwrap();
        let (_, priv_entries) = list_zip(&out_private, EncodingChoice::Auto).unwrap();
        for e in &priv_entries {
            assert_eq!(
                e.modified.as_deref(),
                Some("1980-01-01 00:00:00"),
                "privacy mode should strip timestamp on {}",
                e.path
            );
        }
    }
}
