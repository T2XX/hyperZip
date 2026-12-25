//! Zero-Temporary-File Streaming TAR & Compound Formats (PRD Section 4.1):
//! - `.tar`, `.tar.gz`/`.tgz`, `.tar.zst`/`.tzst`, `.tar.xz`/`.txz`, `.tar.bz2`/`.tbz2`
//! - Single-file streaming codecs: `.gz`, `.zst`, `.xz`, `.bz2`, `.lz4`
//!
//! All compound `.tar.*` pipelines connect `Reader -> Codec Decoder -> tar::Archive` and
//! `tar::Builder -> Codec Encoder -> Writer` directly in memory with ZERO intermediate `.tar` file on disk.

use crate::encoding::{decode_filename, EncodingChoice};
use crate::error::{HyperError, HyperResult};
use crate::formats::zip_engine::create::{deflate_raw_chunk, DEFLATE_WINDOW_BYTES};
use crate::scheduler::{
    build_hybrid_thread_pool, flush_buffered_writes, BufferedExtractFile,
    PARALLEL_WRITE_BATCH_BYTES, PARALLEL_WRITE_BATCH_FILES, PARALLEL_WRITE_MAX_FILE_BYTES,
};
use crate::security::{sanitize_archive_path, validate_symlink_target, ZipBombGuard};
use crate::smart::InputFile;
use crate::split::MultiVolumeReader;
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CompressOptions, CompressionPreset,
    CorruptEntryReport, ExtractOptions, ExtractReport, FaultPolicy, OverwritePolicy,
    ProgressCallback, ProgressEvent, TestReport,
};
use hyperzip_win::cpu::CoreMode;
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::time::Instant;

fn open_decompressed_stream(path: &Path, format: ArchiveFormat) -> HyperResult<Box<dyn Read>> {
    let mv = MultiVolumeReader::open(path)?;
    let buf = BufReader::with_capacity(256 * 1024, mv);
    match format {
        ArchiveFormat::Tar => Ok(Box::new(buf)),
        ArchiveFormat::TarGz | ArchiveFormat::Gz => {
            Ok(Box::new(flate2::read::MultiGzDecoder::new(buf)))
        }
        ArchiveFormat::TarZst | ArchiveFormat::Zst => {
            let dec = zstd::stream::read::Decoder::new(buf)
                .map_err(|e| HyperError::Codec(format!("Zstd decoder init failed: {e}")))?;
            Ok(Box::new(dec))
        }
        ArchiveFormat::TarXz | ArchiveFormat::Xz => Ok(Box::new(xz2::read::XzDecoder::new(buf))),
        ArchiveFormat::TarBz2 | ArchiveFormat::Bz2 => {
            Ok(Box::new(bzip2::read::MultiBzDecoder::new(buf)))
        }
        ArchiveFormat::TarBr | ArchiveFormat::Br => {
            Ok(Box::new(brotli::Decompressor::new(buf, 64 * 1024)))
        }
        ArchiveFormat::TarLz4 | ArchiveFormat::Lz4 => {
            Ok(Box::new(lz4_flex::frame::FrameDecoder::new(buf)))
        }
        other => Err(HyperError::UnsupportedFormat(format!(
            "{:?} is not a tar/stream format",
            other
        ))),
    }
}

/// Strip final compression extension to derive inner filename for single-file `.gz/.zst/.xz/.bz2/.lz4`.
fn inner_single_filename(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("extracted_file");
    if stem.is_empty() {
        "extracted_file".to_string()
    } else {
        stem.to_string()
    }
}

pub fn is_tar_family(fmt: ArchiveFormat) -> bool {
    matches!(
        fmt,
        ArchiveFormat::Tar
            | ArchiveFormat::TarGz
            | ArchiveFormat::TarZst
            | ArchiveFormat::TarXz
            | ArchiveFormat::TarBz2
            | ArchiveFormat::TarBr
            | ArchiveFormat::TarLz4
    )
}

pub fn is_single_stream_format(fmt: ArchiveFormat) -> bool {
    matches!(
        fmt,
        ArchiveFormat::Gz
            | ArchiveFormat::Zst
            | ArchiveFormat::Xz
            | ArchiveFormat::Bz2
            | ArchiveFormat::Lz4
            | ArchiveFormat::Br
    )
}

/// List entries in a `.tar` / `.tar.*` or single-file `.gz`/`.zst`/`.xz`/`.bz2`/`.lz4`.
pub fn list_tar_or_stream(
    path: &Path,
    format: ArchiveFormat,
    encoding: EncodingChoice,
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let mv_meta = MultiVolumeReader::open(path)?;
    let vol_count = mv_meta.volume_count();
    let archive_size = mv_meta.total_len();
    drop(mv_meta);

    if is_single_stream_format(format) {
        let name = inner_single_filename(path);
        let entry = ArchiveEntry {
            index: 0,
            path: name.clone(),
            raw_name: name.into_bytes(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: archive_size, // Exact uncompressed size requires full stream scan
            compressed_size: archive_size,
            modified: None,
            crc32: None,
            encrypted: false,
            method: format.display_name().to_string(),
            comment: None,
        };
        let info = ArchiveInfo {
            path: path.to_path_buf(),
            format,
            archive_size,
            entry_count: 1,
            total_uncompressed: archive_size,
            total_compressed: archive_size,
            has_encrypted_entries: false,
            comment: None,
            detected_encoding: "UTF-8".to_string(),
            is_split: vol_count > 1,
            volume_count: vol_count,
            has_recovery_record: crate::par2::has_par2_set(path),
        };
        return Ok((info, vec![entry]));
    }

    // Zero-temp-file direct streaming TAR reader
    let stream = open_decompressed_stream(path, format)?;
    let mut tar = tar::Archive::new(stream);
    let mut entries = Vec::new();
    let mut total_uncompressed = 0u64;

    let raw_iter = tar
        .entries()
        .map_err(|e| HyperError::CorruptedArchive(format!("TAR read error: {e}")))?;

    for (idx, item_res) in raw_iter.enumerate() {
        let item = match item_res {
            Ok(i) => i,
            Err(_) => break,
        };
        let raw_bytes = item.path_bytes().to_vec();
        let decoded = decode_filename(&raw_bytes, encoding, None);
        let header = item.header();
        let entry_type = header.entry_type();
        let is_dir = entry_type.is_dir();
        let is_symlink = entry_type.is_symlink() || entry_type.is_hard_link();
        let symlink_target = item
            .link_name_bytes()
            .map(|b| decode_filename(&b, encoding, None));
        let size = header.size().unwrap_or(0);
        total_uncompressed = total_uncompressed.saturating_add(size);

        let modified = header.mtime().ok().and_then(|ts| {
            chrono::DateTime::from_timestamp(ts as i64, 0)
                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        });

        entries.push(ArchiveEntry {
            index: idx,
            path: decoded,
            raw_name: raw_bytes,
            is_dir,
            is_symlink,
            symlink_target,
            size,
            compressed_size: 0,
            modified,
            crc32: None,
            encrypted: false,
            method: format.display_name().to_string(),
            comment: None,
        });
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: None,
        detected_encoding: "UTF-8".to_string(),
        is_split: vol_count > 1,
        volume_count: vol_count,
        has_recovery_record: crate::par2::has_par2_set(path),
    };

    Ok((info, entries))
}

/// Create a `.tar`, `.tar.gz`, `.tar.zst`, `.tar.xz`, `.tar.bz2`, or single-file `.gz/.zst/.xz/.bz2`
/// with ZERO intermediate `.tar` temporary files on disk.
pub fn create_tar_or_stream(
    output_path: &Path,
    format: ArchiveFormat,
    files: &[InputFile],
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<u64> {
    let start = Instant::now();
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let out_file = File::create(output_path)?;
    let buf_writer = BufWriter::with_capacity(512 * 1024, out_file);

    let total_input_bytes: u64 = files.iter().filter(|f| !f.is_dir).map(|f| f.size).sum();

    let level = opts.level.unwrap_or(match format {
        // Gzip has only levels 0-9: keep balanced/ultra distinct instead of clamping both to 9.
        ArchiveFormat::TarGz | ArchiveFormat::Gz => match opts.preset {
            CompressionPreset::Fast => 3,
            CompressionPreset::Balanced => 6,
            CompressionPreset::Ultra => 9,
            CompressionPreset::Custom => 6,
        },
        // Fast Zstd pairs level 1 with long-distance matching below to prioritize speed.
        ArchiveFormat::TarZst | ArchiveFormat::Zst => match opts.preset {
            CompressionPreset::Fast => 1,
            CompressionPreset::Balanced => 9,
            CompressionPreset::Ultra => 19,
            CompressionPreset::Custom => 6,
        },
        _ => match opts.preset {
            CompressionPreset::Fast => 3,
            CompressionPreset::Balanced => 9,
            CompressionPreset::Ultra => 19,
            CompressionPreset::Custom => 6,
        },
    });

    let threads = opts.threads.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    }) as u32;

    // Enable Zstd long-distance matching for all standard presets, including fast, so
    // repeated content across large files / duplicated trees is still referenced at high ratios.
    // Pick the smallest power-of-two window that covers the input (capped at 128 MiB)
    // to avoid paying the full long-mode memory cost on small corpora.
    let zstd_ldm_window: Option<u32> = if opts.level.is_none()
        && matches!(
            opts.preset,
            CompressionPreset::Fast | CompressionPreset::Balanced | CompressionPreset::Ultra
        )
        && total_input_bytes > 2 * 1024 * 1024
    {
        let mut window_log = 21u32;
        while window_log < 27 && (1u64 << window_log) < total_input_bytes {
            window_log += 1;
        }
        Some(window_log)
    } else {
        None
    };

    if is_single_stream_format(format) {
        let first_file = files.iter().find(|f| !f.is_dir).ok_or_else(|| {
            HyperError::InvalidArgument("No input file for single-stream compression".into())
        })?;
        let mut src = crate::progress::ProgressReader::new(
            hyperzip_win::fs_io::open_sequential_read(&first_file.disk_path)?,
            progress,
            "compress-stream",
            &first_file.archive_path,
            1,
            1,
            0,
            first_file.size,
            start,
        );
        let mut encoder = make_stream_encoder(
            buf_writer,
            format,
            level,
            threads,
            zstd_ldm_window,
            total_input_bytes,
            opts.core_mode,
        )?;
        let mut buf = vec![0u8; 512 * 1024];
        loop {
            cancel.check()?;
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            encoder.write_all(&buf[..n])?;
        }
        src.finish();
        encoder.finish()?;
        return Ok(std::fs::metadata(output_path)?.len());
    }

    // Compound TAR streaming pipeline: tar::Builder -> StreamEncoder -> BufWriter -> File
    let encoder = make_stream_encoder(
        buf_writer,
        format,
        level,
        threads,
        zstd_ldm_window,
        total_input_bytes,
        opts.core_mode,
    )?;
    let mut tar_builder = tar::Builder::new(encoder);

    let total_entries = files.len();
    let total_bytes = total_input_bytes;
    let mut processed_bytes = 0u64;

    for (idx, item) in files.iter().enumerate() {
        cancel.check()?;
        let arc_name = item.archive_path.replace('\\', "/");
        if opts.privacy_mode {
            let mut header = tar::Header::new_gnu();
            header.set_mtime(0);
            header.set_uid(0);
            header.set_gid(0);
            let _ = header.set_username("");
            let _ = header.set_groupname("");
            if item.is_dir {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                header.set_size(0);
                header.set_cksum();
                tar_builder.append_data(&mut header, &arc_name, std::io::empty())?;
            } else {
                let f = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
                let len = f.metadata()?.len();
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                header.set_size(len);
                header.set_cksum();
                let mut pr = crate::progress::ProgressReader::new(
                    f,
                    progress,
                    "compress-stream",
                    &arc_name,
                    idx + 1,
                    total_entries,
                    processed_bytes,
                    total_bytes,
                    start,
                );
                tar_builder.append_data(&mut header, &arc_name, &mut pr)?;
                processed_bytes += len;
            }
        } else if item.is_dir {
            tar_builder.append_dir(&arc_name, &item.disk_path)?;
        } else {
            // `append_file` only accepts `&mut File`, so build the header from
            // fs metadata ourselves to feed a ProgressReader into `append_data`.
            let f = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
            let meta = f.metadata()?;
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_metadata(&meta);
            header.set_size(meta.len());
            let mut pr = crate::progress::ProgressReader::new(
                f,
                progress,
                "compress-stream",
                &arc_name,
                idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
                start,
            );
            tar_builder.append_data(&mut header, &arc_name, &mut pr)?;
            processed_bytes += item.size;
        }

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "compress-stream".to_string(),
                current_item: arc_name,
                processed_entries: idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
                speed_bytes_per_sec: (processed_bytes as f64) / elapsed,
                percent: if total_bytes > 0 {
                    (processed_bytes as f32 / total_bytes as f32 * 100.0).min(100.0)
                } else {
                    ((idx + 1) as f32 / total_entries.max(1) as f32 * 100.0).min(100.0)
                },
                current_volume: 0,
                total_volumes: 0,
            });
        }
    }

    let encoder = tar_builder.into_inner()?;
    encoder.finish()?;
    Ok(std::fs::metadata(output_path)?.len())
}

/// Chunk size bounds for pigz-style parallel Gzip. Small chunks expose more
/// parallelism on medium inputs; large chunks avoid per-chunk overhead on huge ones.
const GZIP_MT_CHUNK_MIN_BYTES: usize = 128 * 1024;
const GZIP_MT_CHUNK_MAX_BYTES: usize = 1024 * 1024;
const GZIP_MT_WORKERS_MAX: usize = 32;

fn adaptive_gzip_chunk_bytes(total_input_bytes: u64, workers: usize) -> usize {
    // Aim for ~3 chunks per worker so the final batch does not leave cores idle.
    let target = total_input_bytes / (workers.max(1) as u64 * 3).max(1);
    let clamped = target.clamp(
        GZIP_MT_CHUNK_MIN_BYTES as u64,
        GZIP_MT_CHUNK_MAX_BYTES as u64,
    ) as usize;
    // Align down to 64 KiB to keep chunk boundaries cache/page friendly.
    (clamped & !(64 * 1024 - 1)).max(GZIP_MT_CHUNK_MIN_BYTES)
}

/// Pigz-style multi-threaded Gzip writer: buffers input into adaptive chunks and
/// compresses them in parallel into ONE standard Deflate stream (each non-final
/// chunk ends with a byte-aligned Sync flush and carries the previous chunk's
/// trailing 32 KiB as a preset dictionary), wrapped in a single Gzip member.
struct ParallelGzipWriter<W: Write> {
    inner: W,
    level: u32,
    threads: usize,
    core_mode: CoreMode,
    pool: Option<rayon::ThreadPool>,
    chunk_bytes: usize,
    cur: Vec<u8>,
    pending: Vec<Vec<u8>>,
    prev_tail: Vec<u8>,
    crc: crc32fast::Hasher,
    total_in: u64,
    chunk_index: usize,
    in_flight: usize,
}

impl<W: Write> ParallelGzipWriter<W> {
    fn new(
        mut inner: W,
        level: u32,
        threads: usize,
        core_mode: CoreMode,
        total_input_bytes: u64,
    ) -> HyperResult<Self> {
        // Standard Gzip header: magic, CM=deflate, no flags, zero mtime, XFL=0, OS=unknown.
        inner.write_all(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff])?;
        let workers = threads.clamp(1, GZIP_MT_WORKERS_MAX);
        let chunk_bytes = adaptive_gzip_chunk_bytes(total_input_bytes, workers);
        Ok(Self {
            inner,
            level: level.min(9),
            threads: workers,
            core_mode,
            pool: None,
            chunk_bytes,
            cur: Vec::with_capacity(chunk_bytes),
            pending: Vec::with_capacity(workers),
            prev_tail: Vec::with_capacity(DEFLATE_WINDOW_BYTES),
            crc: crc32fast::Hasher::new(),
            total_in: 0,
            chunk_index: 0,
            in_flight: workers,
        })
    }

    fn compress_batch(&mut self, is_final: bool) -> HyperResult<()> {
        if self.pending.is_empty() {
            if !is_final {
                return Ok(());
            }
            // Every earlier chunk ended with a Sync flush (BFINAL=0); emit an empty
            // final block so the Deflate stream is properly terminated.
            self.pending.push(Vec::new());
        }
        let chunks = std::mem::take(&mut self.pending);
        let base_index = self.chunk_index;
        self.chunk_index += chunks.len();
        let level = self.level;
        let prev_tail = &self.prev_tail;
        let last_j = chunks.len() - 1;

        let compress_one = |j: usize, c: &[u8]| -> HyperResult<Vec<u8>> {
            let is_last = is_final && j == last_j;
            let dict: Option<&[u8]> = if base_index + j == 0 {
                None
            } else if j == 0 {
                Some(prev_tail.as_slice())
            } else {
                let prev = &chunks[j - 1];
                let tail_start = prev.len().saturating_sub(DEFLATE_WINDOW_BYTES);
                Some(&prev[tail_start..])
            };
            deflate_raw_chunk(c, level, dict, is_last)
        };

        let results: Vec<HyperResult<Vec<u8>>> = if chunks.len() > 1 && self.threads > 1 {
            if self.pool.is_none() {
                self.pool = build_hybrid_thread_pool(Some(self.threads), self.core_mode).ok();
            }
            if let Some(pool) = &self.pool {
                pool.install(|| {
                    chunks
                        .par_iter()
                        .enumerate()
                        .map(|(j, c)| compress_one(j, c))
                        .collect()
                })
            } else {
                chunks
                    .iter()
                    .enumerate()
                    .map(|(j, c)| compress_one(j, c))
                    .collect()
            }
        } else {
            chunks
                .iter()
                .enumerate()
                .map(|(j, c)| compress_one(j, c))
                .collect()
        };

        if let Some(last_chunk) = chunks.last() {
            let tail_start = last_chunk.len().saturating_sub(DEFLATE_WINDOW_BYTES);
            self.prev_tail.clear();
            self.prev_tail.extend_from_slice(&last_chunk[tail_start..]);
        }
        for res in results {
            let comp = res?;
            self.inner.write_all(&comp)?;
        }
        Ok(())
    }

    fn finish(mut self) -> HyperResult<W> {
        if !self.cur.is_empty() {
            let tail = std::mem::take(&mut self.cur);
            self.pending.push(tail);
        }
        self.compress_batch(true)?;
        let crc = self.crc.clone().finalize();
        let mut trailer = [0u8; 8];
        trailer[0..4].copy_from_slice(&crc.to_le_bytes());
        trailer[4..8].copy_from_slice(&(self.total_in as u32).to_le_bytes());
        self.inner.write_all(&trailer)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for ParallelGzipWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.crc.update(buf);
        self.total_in += buf.len() as u64;
        let mut rest = buf;
        while !rest.is_empty() {
            let space = self.chunk_bytes - self.cur.len();
            let take = space.min(rest.len());
            self.cur.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            if self.cur.len() == self.chunk_bytes {
                let chunk = std::mem::replace(&mut self.cur, Vec::with_capacity(self.chunk_bytes));
                self.pending.push(chunk);
                if self.pending.len() >= self.in_flight {
                    self.compress_batch(false)
                        .map_err(|e| std::io::Error::other(e.to_string()))?;
                }
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

enum StreamEncoder<W: Write> {
    Raw(W),
    Gzip(ParallelGzipWriter<W>),
    Zstd(zstd::stream::write::Encoder<'static, W>),
    Xz(xz2::write::XzEncoder<W>),
    Bzip2(bzip2::write::BzEncoder<W>),
    Lz4(lz4_flex::frame::FrameEncoder<W>),
    Brotli(Box<brotli::CompressorWriter<W>>),
}

impl<W: Write> Write for StreamEncoder<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Raw(w) => w.write(buf),
            Self::Gzip(w) => w.write(buf),
            Self::Zstd(w) => w.write(buf),
            Self::Xz(w) => w.write(buf),
            Self::Bzip2(w) => w.write(buf),
            Self::Lz4(w) => w.write(buf),
            Self::Brotli(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Raw(w) => w.flush(),
            Self::Gzip(w) => w.flush(),
            Self::Zstd(w) => w.flush(),
            Self::Xz(w) => w.flush(),
            Self::Bzip2(w) => w.flush(),
            Self::Lz4(w) => w.flush(),
            Self::Brotli(w) => w.flush(),
        }
    }
}

impl<W: Write> StreamEncoder<W> {
    fn finish(self) -> HyperResult<()> {
        match self {
            Self::Raw(mut w) => w.flush()?,
            Self::Gzip(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
            Self::Zstd(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
            Self::Xz(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
            Self::Bzip2(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
            Self::Lz4(w) => {
                let mut inner = w
                    .finish()
                    .map_err(|e| HyperError::Codec(format!("LZ4 finish failed: {e}")))?;
                inner.flush()?;
            }
            Self::Brotli(mut w) => {
                w.flush()?;
                let mut inner = w.into_inner();
                inner.flush()?;
            }
        }
        Ok(())
    }
}

fn make_stream_encoder<W: Write>(
    writer: W,
    format: ArchiveFormat,
    level: i32,
    threads: u32,
    zstd_ldm_window: Option<u32>,
    total_input_bytes: u64,
    core_mode: CoreMode,
) -> HyperResult<StreamEncoder<W>> {
    match format {
        ArchiveFormat::Tar => Ok(StreamEncoder::Raw(writer)),
        ArchiveFormat::TarGz | ArchiveFormat::Gz => {
            let lv = level.clamp(0, 9) as u32;
            Ok(StreamEncoder::Gzip(ParallelGzipWriter::new(
                writer,
                lv,
                threads.max(1) as usize,
                core_mode,
                total_input_bytes,
            )?))
        }
        ArchiveFormat::TarZst | ArchiveFormat::Zst => {
            let lv = level.clamp(1, 22);
            let mut enc = zstd::stream::write::Encoder::new(writer, lv)
                .map_err(|e| HyperError::Codec(format!("Zstd encoder init failed: {e}")))?;
            // Enable native multi-threaded Zstd frame compression!
            let _ = enc.multithread(threads.clamp(1, 64));
            if let Some(window_log) = zstd_ldm_window {
                let _ = enc.window_log(window_log);
                let _ = enc.long_distance_matching(true);
            }
            Ok(StreamEncoder::Zstd(enc))
        }
        ArchiveFormat::TarXz | ArchiveFormat::Xz => {
            let lv = level.clamp(0, 9) as u32;
            Ok(StreamEncoder::Xz(xz2::write::XzEncoder::new(writer, lv)))
        }
        ArchiveFormat::TarBz2 | ArchiveFormat::Bz2 => {
            let lv = level.clamp(1, 9) as u32;
            Ok(StreamEncoder::Bzip2(bzip2::write::BzEncoder::new(
                writer,
                bzip2::Compression::new(lv),
            )))
        }
        ArchiveFormat::TarLz4 | ArchiveFormat::Lz4 => Ok(StreamEncoder::Lz4(
            lz4_flex::frame::FrameEncoder::new(writer),
        )),
        ArchiveFormat::TarBr | ArchiveFormat::Br => {
            let quality = level.clamp(0, 11) as u32;
            Ok(StreamEncoder::Brotli(Box::new(
                brotli::CompressorWriter::new(writer, 64 * 1024, quality, 22),
            )))
        }
        other => Err(HyperError::UnsupportedFormat(format!(
            "Cannot write stream format {:?}",
            other
        ))),
    }
}

/// Extract `.tar`, `.tar.*`, or single-file `.gz`/`.zst`/`.xz`/`.bz2`/`.lz4` directly
/// without any intermediate temporary `.tar` file on disk.
pub fn extract_tar_or_stream(
    archive_path: &Path,
    format: ArchiveFormat,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;

    let guard = ZipBombGuard::new(opts.security.clone());
    let policy = OverwritePolicy::from_options(opts);
    let mut stream = open_decompressed_stream(archive_path, format)?;

    if is_single_stream_format(format) {
        let inner_name = inner_single_filename(archive_path);
        let desired = sanitize_archive_path(&inner_name, dest_root, &opts.security)?;
        let Some(out_path) = policy.resolve(&desired) else {
            return Ok(ExtractReport {
                output_dir: dest_root.to_path_buf(),
                extracted_files: 0,
                extracted_dirs: 0,
                total_bytes: 0,
                skipped_corrupt: Vec::new(),
                warnings: Vec::new(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                smart_subfolder_created: false,
                skipped_existing: 1,
            });
        };
        let mut out_file = File::create(&out_path)?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut total = 0u64;
        let compressed_size = std::fs::metadata(archive_path)
            .map(|m| m.len())
            .unwrap_or(0);
        loop {
            cancel.check()?;
            let n = stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            guard.record_written_bytes(&inner_name, n as u64, total, compressed_size)?;
            out_file.write_all(&buf[..n])?;
        }
        return Ok(ExtractReport {
            output_dir: dest_root.to_path_buf(),
            extracted_files: 1,
            extracted_dirs: 0,
            total_bytes: total,
            skipped_corrupt: Vec::new(),
            warnings: Vec::new(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            smart_subfolder_created: false,
            skipped_existing: 0,
        });
    }

    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    let mut tar = tar::Archive::new(stream);
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut total_bytes = 0u64;
    let mut skipped_existing = 0usize;
    let mut skipped_corrupt = Vec::new();
    let mut warnings = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    let write_pool = build_hybrid_thread_pool(opts.threads, opts.core_mode)?;
    let mut write_batch: Vec<BufferedExtractFile> = Vec::new();
    let mut write_batch_bytes = 0usize;

    let entries = tar
        .entries()
        .map_err(|e| HyperError::CorruptedArchive(format!("TAR stream error: {e}")))?;

    for (idx, item_res) in entries.enumerate() {
        cancel.check()?;
        let mut item = match item_res {
            Ok(i) => i,
            Err(e) => {
                if opts.fault_policy == FaultPolicy::Strict {
                    return Err(HyperError::CorruptedArchive(format!(
                        "TAR entry error: {e}"
                    )));
                }
                skipped_corrupt.push(CorruptEntryReport {
                    entry_path: format!("<tar entry #{idx}>"),
                    reason: e.to_string(),
                    offset: None,
                });
                break;
            }
        };

        let raw_path = item.path_bytes().to_vec();
        let decoded = decode_filename(&raw_path, opts.encoding, None);
        let trimmed = decoded.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        if !selected_set.is_empty() && !selected_set.contains(trimmed) {
            continue;
        }

        let out_path = sanitize_archive_path(&decoded, dest_root, &opts.security)?;
        let entry_type = item.header().entry_type();
        let size = item.header().size().unwrap_or(0);
        guard.check_entry_header(&decoded, 0, size)?;

        if entry_type.is_dir() {
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
            continue;
        }

        if entry_type.is_symlink() || entry_type.is_hard_link() {
            if let Some(link_bytes) = item.link_name_bytes() {
                let target = decode_filename(&link_bytes, opts.encoding, None);
                validate_symlink_target(&decoded, &target, &opts.security)?;
                warnings.push(format!(
                    "Symlink '{}' -> '{}' validated (skipped creating OS symlink without elevation)",
                    decoded, target
                ));
            }
            continue;
        }

        if !entry_type.is_file() {
            continue;
        }
        let Some(out_path) = policy.resolve(&out_path) else {
            skipped_existing += 1;
            continue;
        };

        let buffered = size <= PARALLEL_WRITE_MAX_FILE_BYTES;
        let mut out_file = if buffered {
            None
        } else {
            Some(hyperzip_win::fs_io::create_preallocated_file(
                &out_path, size,
            )?)
        };
        let mut data_buf: Vec<u8> = if buffered {
            Vec::with_capacity(size as usize)
        } else {
            Vec::new()
        };
        let mut entry_written = 0u64;
        loop {
            cancel.check()?;
            let n = item.read(&mut buf)?;
            if n == 0 {
                break;
            }
            entry_written += n as u64;
            guard.record_written_bytes(&decoded, n as u64, entry_written, 0)?;
            if let Some(out_file) = out_file.as_mut() {
                out_file.write_all(&buf[..n])?;
            } else {
                data_buf.extend_from_slice(&buf[..n]);
            }
        }
        if buffered {
            write_batch_bytes += data_buf.len();
            write_batch.push(BufferedExtractFile {
                path: out_path,
                size: entry_written,
                data: data_buf,
            });
            if write_batch.len() >= PARALLEL_WRITE_BATCH_FILES
                || write_batch_bytes >= PARALLEL_WRITE_BATCH_BYTES
            {
                flush_buffered_writes(&write_pool, &mut write_batch)?;
                write_batch_bytes = 0;
            }
        }

        extracted_files += 1;
        total_bytes += entry_written;

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "extract-stream".to_string(),
                current_item: decoded,
                processed_entries: idx + 1,
                total_entries: idx + 1,
                processed_bytes: total_bytes,
                total_bytes,
                speed_bytes_per_sec: (total_bytes as f64) / elapsed,
                percent: 0.0,
                current_volume: 0,
                total_volumes: 0,
            });
        }
    }

    flush_buffered_writes(&write_pool, &mut write_batch)?;

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs,
        total_bytes,
        skipped_corrupt,
        warnings,
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

/// Read a single entry from `.tar` / `.tar.*` / single-stream into memory for preview/drag-drop.
pub fn read_tar_or_stream_entry_bytes(
    archive_path: &Path,
    format: ArchiveFormat,
    entry_path: &str,
    encoding: EncodingChoice,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let stream = open_decompressed_stream(archive_path, format)?;
    if is_single_stream_format(format) {
        let mut buf = Vec::new();
        let mut limited = stream.take(max_bytes as u64);
        limited.read_to_end(&mut buf)?;
        return Ok(buf);
    }

    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let mut tar = tar::Archive::new(stream);
    for item_res in tar
        .entries()
        .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?
    {
        let item = item_res.map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
        let decoded = decode_filename(&item.path_bytes(), encoding, None);
        if decoded.trim_matches('/') == target {
            let mut buf = Vec::new();
            let mut limited = item.take(max_bytes as u64);
            limited.read_to_end(&mut buf)?;
            return Ok(buf);
        }
    }

    Err(HyperError::InvalidArgument(format!(
        "Entry '{entry_path}' not found in TAR stream"
    )))
}

/// Test `.tar` / `.tar.*` / single-stream archive integrity & security compliance.
pub fn test_tar_or_stream(
    archive_path: &Path,
    format: ArchiveFormat,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<TestReport> {
    let start = Instant::now();
    let mut stream = open_decompressed_stream(archive_path, format)?;
    let guard = ZipBombGuard::new(opts.security.clone());
    let dummy_root = Path::new(".");

    let mut checked = 0usize;
    let mut corrupted = Vec::new();
    let mut security_alerts = Vec::new();

    if is_single_stream_format(format) {
        let mut sink = std::io::sink();
        match std::io::copy(&mut stream, &mut sink) {
            Ok(_) => checked = 1,
            Err(e) => corrupted.push(CorruptEntryReport {
                entry_path: inner_single_filename(archive_path),
                reason: e.to_string(),
                offset: None,
            }),
        }
    } else {
        let mut tar = tar::Archive::new(stream);
        match tar.entries() {
            Ok(iter) => {
                for (idx, item_res) in iter.enumerate() {
                    cancel.check()?;
                    match item_res {
                        Ok(mut item) => {
                            let name = decode_filename(&item.path_bytes(), opts.encoding, None);
                            if let Err(e) = sanitize_archive_path(&name, dummy_root, &opts.security)
                            {
                                security_alerts.push(e.to_string());
                            }
                            if item.header().entry_type().is_symlink()
                                || item.header().entry_type().is_hard_link()
                            {
                                if let Some(lb) = item.link_name_bytes() {
                                    let target = decode_filename(&lb, opts.encoding, None);
                                    if let Err(e) =
                                        validate_symlink_target(&name, &target, &opts.security)
                                    {
                                        security_alerts.push(e.to_string());
                                    }
                                }
                            }
                            if let Err(e) = guard.check_entry_header(
                                &name,
                                0,
                                item.header().size().unwrap_or(0),
                            ) {
                                security_alerts.push(e.to_string());
                            }
                            if let Err(e) = std::io::copy(&mut item, &mut std::io::sink()) {
                                corrupted.push(CorruptEntryReport {
                                    entry_path: name,
                                    reason: e.to_string(),
                                    offset: None,
                                });
                            }
                            checked += 1;
                        }
                        Err(e) => {
                            corrupted.push(CorruptEntryReport {
                                entry_path: format!("<tar entry #{idx}>"),
                                reason: e.to_string(),
                                offset: None,
                            });
                            break;
                        }
                    }
                }
            }
            Err(e) => corrupted.push(CorruptEntryReport {
                entry_path: "<tar stream>".to_string(),
                reason: e.to_string(),
                offset: None,
            }),
        }
    }

    Ok(TestReport {
        archive_path: archive_path.to_path_buf(),
        format,
        ok: corrupted.is_empty() && security_alerts.is_empty(),
        checked_entries: checked,
        skipped_entries: 0,
        corrupted_entries: corrupted,
        security_alerts,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// Modify an existing `.tar` / `.tar.*` archive (add/delete entries).
pub fn modify_tar(
    archive_path: &Path,
    format: ArchiveFormat,
    add_files: &[InputFile],
    delete_paths: &[String],
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    let tmp_dir = tempfile::tempdir()?;
    let extract_prog = crate::progress::scale_progress(progress, "modify", 0.0, 50.0);
    extract_tar_or_stream(
        archive_path,
        format,
        tmp_dir.path(),
        &ExtractOptions::default(),
        cancel,
        extract_prog.as_ref(),
    )?;

    let delete_set: HashSet<String> = delete_paths
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let replace_set: HashSet<String> = add_files
        .iter()
        .map(|f| {
            f.archive_path
                .replace('\\', "/")
                .trim_matches('/')
                .to_string()
        })
        .collect();

    let mut rebuilt = Vec::new();
    for entry in walkdir::WalkDir::new(tmp_dir.path()).into_iter().flatten() {
        if entry.path() == tmp_dir.path() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(tmp_dir.path())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let norm = rel.trim_matches('/').to_string();
        if delete_set.contains(&norm) || replace_set.contains(&norm) {
            continue;
        }
        let meta = entry.metadata()?;
        rebuilt.push(InputFile {
            disk_path: entry.path().to_path_buf(),
            archive_path: rel,
            size: if meta.is_file() { meta.len() } else { 0 },
            is_dir: meta.is_dir(),
        });
    }
    rebuilt.extend_from_slice(add_files);

    let tmp_out = archive_path.with_extension("tar.hzip_tmp");
    let create_prog = crate::progress::scale_progress(progress, "modify", 50.0, 50.0);
    create_tar_or_stream(
        &tmp_out,
        format,
        &rebuilt,
        opts,
        cancel,
        create_prog.as_ref(),
    )?;
    std::fs::rename(&tmp_out, archive_path)?;
    Ok(())
}

/// Rename a single file or directory entry inside a `.tar` / `.tar.*` archive.
pub fn rename_tar_entry(
    archive_path: &Path,
    format: ArchiveFormat,
    old_path: &str,
    new_path: &str,
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    rename_tar_entries(
        archive_path,
        format,
        &[(old_path.to_string(), new_path.to_string())],
        opts,
        cancel,
        progress,
    )
}

/// Rename and/or move multiple entries inside a `.tar` / `.tar.*` archive in one rebuild pass.
pub fn rename_tar_entries(
    archive_path: &Path,
    format: ArchiveFormat,
    mappings: &[(String, String)],
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<()> {
    let rules: Vec<(String, String)> = mappings
        .iter()
        .map(|(o, n)| {
            (
                o.replace('\\', "/").trim_matches('/').to_string(),
                n.replace('\\', "/").trim_matches('/').to_string(),
            )
        })
        .filter(|(o, n)| !o.is_empty() && !n.is_empty() && o != n)
        .collect();
    if rules.is_empty() {
        return Ok(());
    }

    let tmp_dir = tempfile::tempdir()?;
    let extract_prog = crate::progress::scale_progress(progress, "rename", 0.0, 50.0);
    extract_tar_or_stream(
        archive_path,
        format,
        tmp_dir.path(),
        &ExtractOptions::default(),
        cancel,
        extract_prog.as_ref(),
    )?;

    crate::formats::apply_extracted_renames(tmp_dir.path(), &rules)?;

    let mut rebuilt = Vec::new();
    for entry in walkdir::WalkDir::new(tmp_dir.path()).into_iter().flatten() {
        cancel.check()?;
        if entry.path() == tmp_dir.path() {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(tmp_dir.path())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let meta = entry.metadata()?;
        rebuilt.push(InputFile {
            disk_path: entry.path().to_path_buf(),
            archive_path: rel,
            size: if meta.is_file() { meta.len() } else { 0 },
            is_dir: meta.is_dir(),
        });
    }

    let parent = archive_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp_out = tempfile::NamedTempFile::new_in(parent)?;
    let create_prog = crate::progress::scale_progress(progress, "rename", 50.0, 50.0);
    create_tar_or_stream(
        tmp_out.path(),
        format,
        &rebuilt,
        opts,
        cancel,
        create_prog.as_ref(),
    )?;
    tmp_out.flush()?;
    tmp_out
        .persist(archive_path)
        .map_err(|e| HyperError::Io(e.error))?;
    Ok(())
}
