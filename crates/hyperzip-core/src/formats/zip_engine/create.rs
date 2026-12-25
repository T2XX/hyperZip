use super::*;
use std::borrow::Cow;

/// Maximum single-file size eligible for in-memory parallel batch compression.
const PARALLEL_ZIP_MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum cumulative raw bytes per parallel batch (bounds peak memory).
const PARALLEL_ZIP_BATCH_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum number of entries per parallel batch.
const PARALLEL_ZIP_BATCH_FILES: usize = 4096;

/// Minimum file size for the multi-threaded zstd fast path (matches the small-file
/// parallel batch cutoff, so every "large" zstd file uses the chunk-parallel path).
const LARGE_FILE_MT_ZSTD_MIN_BYTES: u64 = 16 * 1024 * 1024;

/// Chunk size for the parallel zstd fast path: each chunk becomes an independent
/// standard zstd frame. Memory bound ≈ 2 × workers × this value.
const MT_ZSTD_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// Minimum file size for the pigz-style parallel Deflate fast path.
const LARGE_FILE_MT_DEFLATE_MIN_BYTES: u64 = 16 * 1024 * 1024;

/// Chunk size for parallel Deflate (pigz-style) compression of large files.
const MT_DEFLATE_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// Deflate sliding window carried into each parallel chunk after the first.
pub(crate) const DEFLATE_WINDOW_BYTES: usize = 32 * 1024;

/// Convert an already-open file's modification time to a `zip::DateTime`, avoiding
/// a second path-based metadata lookup per entry in the parallel batch path.
fn file_modified_to_zip_datetime(file: &File) -> zip::DateTime {
    let Ok(meta) = file.metadata() else {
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

fn zip_datetime_to_dos(dt: zip::DateTime) -> (u16, u16) {
    let t = ((dt.hour() as u16) << 11) | ((dt.minute() as u16) << 5) | (dt.second() as u16 / 2);
    let d = (dt.year().saturating_sub(1980) << 9) | ((dt.month() as u16) << 5) | dt.day() as u16;
    (t, d)
}

fn zip_version_needed(method: u16) -> u16 {
    match method {
        0 => 10,
        8 => 20,
        12 => 46,
        93 => 45,
        _ => 20,
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_local_header(
    out: &mut [u8; 30],
    version_needed: u16,
    flags: u16,
    method: u16,
    dos_time: u16,
    dos_date: u16,
    crc: u32,
    comp_size: u32,
    uncomp_size: u32,
    name_len: u16,
    extra_len: u16,
) {
    out[0..4].copy_from_slice(&0x0403_4b50u32.to_le_bytes());
    out[4..6].copy_from_slice(&version_needed.to_le_bytes());
    out[6..8].copy_from_slice(&flags.to_le_bytes());
    out[8..10].copy_from_slice(&method.to_le_bytes());
    out[10..12].copy_from_slice(&dos_time.to_le_bytes());
    out[12..14].copy_from_slice(&dos_date.to_le_bytes());
    out[14..18].copy_from_slice(&crc.to_le_bytes());
    out[18..22].copy_from_slice(&comp_size.to_le_bytes());
    out[22..26].copy_from_slice(&uncomp_size.to_le_bytes());
    out[26..28].copy_from_slice(&name_len.to_le_bytes());
    out[28..30].copy_from_slice(&extra_len.to_le_bytes());
}

/// State for an in-progress streaming entry whose CRC/size fields are patched once
/// all payload bytes have been written directly into the archive stream.
pub(super) struct StreamHeaderState {
    header_offset: u64,
    data_start: u64,
    dos_time: u16,
    dos_date: u16,
    flags: u16,
    method: u16,
    version_needed: u16,
    zip64: bool,
}

/// Lightweight streaming ZIP writer over `Write + Seek`.
///
/// Writes Local File Headers and raw (already-compressed) payload bytes sequentially
/// into the archive `BufWriter` and accumulates Central Directory records in a single
/// contiguous buffer emitted at `finish`. No per-entry temporary ZIP wrappers,
/// `ZipArchive` re-parsing, or `raw_copy_file` copies.
pub(super) struct ZipStreamWriter<W: Write + Seek> {
    inner: W,
    offset: u64,
    cd_buf: Vec<u8>,
    entries: u64,
    comment: Vec<u8>,
}

impl<W: Write + Seek> ZipStreamWriter<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            offset: 0,
            cd_buf: Vec::with_capacity(64 * 1024),
            entries: 0,
            comment: Vec::new(),
        }
    }

    pub(super) fn set_comment(&mut self, comment: &str) {
        self.comment.clear();
        self.comment
            .extend_from_slice(&comment.as_bytes()[..comment.len().min(u16::MAX as usize)]);
    }

    fn write_bytes(&mut self, buf: &[u8]) -> HyperResult<()> {
        self.inner.write_all(buf)?;
        self.offset += buf.len() as u64;
        Ok(())
    }

    pub(super) fn write_payload(&mut self, buf: &[u8]) -> HyperResult<()> {
        self.write_bytes(buf)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_cd_record(
        &mut self,
        name: &[u8],
        flags: u16,
        method: u16,
        version_needed: u16,
        dos_time: u16,
        dos_date: u16,
        crc: u32,
        comp_size: u64,
        uncomp_size: u64,
        header_offset: u64,
        external_attrs: u32,
    ) -> HyperResult<()> {
        if name.len() > u16::MAX as usize {
            return Err(HyperError::Codec("ZIP entry name too long".into()));
        }
        let z_u = uncomp_size >= 0xFFFF_FFFF;
        let z_c = comp_size >= 0xFFFF_FFFF;
        let z_o = header_offset >= 0xFFFF_FFFF;
        let z_count = (z_u as u16) + (z_c as u16) + (z_o as u16);
        let extra_len: u16 = if z_count > 0 { 4 + z_count * 8 } else { 0 };

        let mut cd = [0u8; 46];
        cd[0..4].copy_from_slice(&0x0201_4b50u32.to_le_bytes());
        cd[4..6].copy_from_slice(&((3u16 << 8) | version_needed).to_le_bytes()); // Unix host
        cd[6..8].copy_from_slice(&version_needed.to_le_bytes());
        cd[8..10].copy_from_slice(&flags.to_le_bytes());
        cd[10..12].copy_from_slice(&method.to_le_bytes());
        cd[12..14].copy_from_slice(&dos_time.to_le_bytes());
        cd[14..16].copy_from_slice(&dos_date.to_le_bytes());
        cd[16..20].copy_from_slice(&crc.to_le_bytes());
        cd[20..24]
            .copy_from_slice(&(if z_c { 0xFFFF_FFFF } else { comp_size as u32 }).to_le_bytes());
        cd[24..28]
            .copy_from_slice(&(if z_u { 0xFFFF_FFFF } else { uncomp_size as u32 }).to_le_bytes());
        cd[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        cd[30..32].copy_from_slice(&extra_len.to_le_bytes());
        // comment len (32..34), disk start (34..36), internal attrs (36..38) remain 0
        cd[38..42].copy_from_slice(&external_attrs.to_le_bytes());
        cd[42..46].copy_from_slice(
            &(if z_o {
                0xFFFF_FFFF
            } else {
                header_offset as u32
            })
            .to_le_bytes(),
        );
        self.cd_buf.extend_from_slice(&cd);
        self.cd_buf.extend_from_slice(name);

        if z_count > 0 {
            let mut extra = [0u8; 28];
            extra[0..2].copy_from_slice(&0x0001u16.to_le_bytes());
            extra[2..4].copy_from_slice(&(8 * z_count).to_le_bytes());
            let mut pos = 4;
            for (needed, val) in [(z_u, uncomp_size), (z_c, comp_size), (z_o, header_offset)] {
                if needed {
                    extra[pos..pos + 8].copy_from_slice(&val.to_le_bytes());
                    pos += 8;
                }
            }
            self.cd_buf.extend_from_slice(&extra[..pos]);
        }
        self.entries += 1;
        Ok(())
    }

    /// Append a complete pre-compressed entry (Local Header + raw stream) and record
    /// its Central Directory entry.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_raw_entry(
        &mut self,
        name: &str,
        method: u16,
        version_needed: u16,
        dos_time: u16,
        dos_date: u16,
        crc: u32,
        comp: &[u8],
        uncomp_size: u64,
    ) -> HyperResult<()> {
        let name_bytes = name.as_bytes();
        if name_bytes.len() > u16::MAX as usize || comp.len() as u64 >= 0xFFFF_FFFF {
            return Err(HyperError::Codec(
                "ZIP raw entry exceeds classic limits".into(),
            ));
        }
        let flags: u16 = if name.is_ascii() { 0 } else { 0x0800 };
        let header_offset = self.offset;
        let comp_size = comp.len() as u32;
        let mut lfh = [0u8; 30];
        encode_local_header(
            &mut lfh,
            version_needed,
            flags,
            method,
            dos_time,
            dos_date,
            crc,
            comp_size,
            uncomp_size as u32,
            name_bytes.len() as u16,
            0,
        );
        self.write_bytes(&lfh)?;
        self.write_bytes(name_bytes)?;
        self.write_bytes(comp)?;
        self.push_cd_record(
            name_bytes,
            flags,
            method,
            version_needed,
            dos_time,
            dos_date,
            crc,
            comp_size as u64,
            uncomp_size,
            header_offset,
            0o100644u32 << 16,
        )
    }

    pub(super) fn add_directory(
        &mut self,
        item: &InputFile,
        arc_name: &str,
        privacy_mode: bool,
    ) -> HyperResult<()> {
        let dir_name: Cow<'_, str> = if arc_name.ends_with('/') {
            Cow::Borrowed(arc_name)
        } else {
            Cow::Owned(format!("{arc_name}/"))
        };
        let name = dir_name.as_bytes();
        if name.len() > u16::MAX as usize {
            return Err(HyperError::Codec("ZIP entry name too long".into()));
        }
        let flags: u16 = if name.is_ascii() { 0 } else { 0x0800 };
        let (dos_time, dos_date) = if privacy_mode {
            zip_datetime_to_dos(zip::DateTime::default())
        } else {
            zip_datetime_to_dos(fs_modified_to_zip_datetime(&item.disk_path))
        };
        let header_offset = self.offset;
        let mut lfh = [0u8; 30];
        encode_local_header(
            &mut lfh,
            20,
            flags,
            0,
            dos_time,
            dos_date,
            0,
            0,
            0,
            name.len() as u16,
            0,
        );
        self.write_bytes(&lfh)?;
        self.write_bytes(name)?;
        self.push_cd_record(
            name,
            flags,
            0,
            20,
            dos_time,
            dos_date,
            0,
            0,
            0,
            header_offset,
            (0o40755u32 << 16) | 0x10,
        )
    }

    /// Write a placeholder Local Header for a streaming entry; sizes/CRC are patched
    /// by `finish_stream_entry` once the stream is complete.
    pub(super) fn begin_stream_entry(
        &mut self,
        name: &str,
        method: u16,
        version_needed: u16,
        dos_time: u16,
        dos_date: u16,
        uncomp_size_hint: u64,
    ) -> HyperResult<StreamHeaderState> {
        let name_bytes = name.as_bytes();
        if name_bytes.len() > u16::MAX as usize {
            return Err(HyperError::Codec("ZIP entry name too long".into()));
        }
        let zip64 = uncomp_size_hint >= 0xFFFF_FFFF;
        let mut flags: u16 = if name.is_ascii() { 0 } else { 0x0800 };
        let mut version_needed = version_needed;
        let mut extra = [0u8; 20];
        if zip64 {
            flags |= 0x08; // data descriptor
            version_needed = version_needed.max(45);
            extra[0..2].copy_from_slice(&0x0001u16.to_le_bytes());
            extra[2..4].copy_from_slice(&16u16.to_le_bytes());
            extra[4..12].copy_from_slice(&uncomp_size_hint.to_le_bytes());
            // extra[12..20] = 0 placeholder for compressed size
        }
        let header_offset = self.offset;
        let mut lfh = [0u8; 30];
        encode_local_header(
            &mut lfh,
            version_needed,
            flags,
            method,
            dos_time,
            dos_date,
            0,
            if zip64 { u32::MAX } else { 0 },
            if zip64 {
                u32::MAX
            } else {
                uncomp_size_hint as u32
            },
            name_bytes.len() as u16,
            if zip64 { 20 } else { 0 },
        );
        self.write_bytes(&lfh)?;
        if zip64 {
            self.write_bytes(&extra)?;
        }
        self.write_bytes(name_bytes)?;
        let data_start = self.offset;
        Ok(StreamHeaderState {
            header_offset,
            data_start,
            dos_time,
            dos_date,
            flags,
            method,
            version_needed,
            zip64,
        })
    }

    pub(super) fn finish_stream_entry(
        &mut self,
        state: StreamHeaderState,
        name: &str,
        crc: u32,
        uncomp_size: u64,
    ) -> HyperResult<()> {
        let comp_size = self.offset - state.data_start;
        if state.zip64 {
            let mut dd = [0u8; 24];
            dd[0..4].copy_from_slice(&0x0807_4b50u32.to_le_bytes());
            dd[4..8].copy_from_slice(&crc.to_le_bytes());
            dd[8..16].copy_from_slice(&comp_size.to_le_bytes());
            dd[16..24].copy_from_slice(&uncomp_size.to_le_bytes());
            self.write_bytes(&dd)?;
        } else if comp_size < 0xFFFF_FFFF && uncomp_size < 0xFFFF_FFFF {
            let mut patch = [0u8; 12];
            patch[0..4].copy_from_slice(&crc.to_le_bytes());
            patch[4..8].copy_from_slice(&(comp_size as u32).to_le_bytes());
            patch[8..12].copy_from_slice(&(uncomp_size as u32).to_le_bytes());
            self.inner.seek(SeekFrom::Start(state.header_offset + 14))?;
            self.inner.write_all(&patch)?;
            self.inner.seek(SeekFrom::Start(self.offset))?;
        } else {
            return Err(HyperError::Codec(
                "ZIP entry overflowed u32 size fields".into(),
            ));
        }
        self.push_cd_record(
            name.as_bytes(),
            state.flags,
            state.method,
            state.version_needed,
            state.dos_time,
            state.dos_date,
            crc,
            comp_size,
            uncomp_size,
            state.header_offset,
            0o100644u32 << 16,
        )
    }

    pub(super) fn finish(mut self) -> HyperResult<W> {
        let cd_offset = self.offset;
        let cd_size = self.cd_buf.len() as u64;
        self.inner.write_all(&self.cd_buf)?;
        self.offset += cd_size;

        let count = self.entries;
        let need_zip64 =
            count >= u16::MAX as u64 || cd_offset >= 0xFFFF_FFFF || cd_size >= 0xFFFF_FFFF;
        if need_zip64 {
            let zip64_eocd_offset = self.offset;
            let mut z = [0u8; 56];
            z[0..4].copy_from_slice(&0x0606_4b50u32.to_le_bytes());
            z[4..12].copy_from_slice(&44u64.to_le_bytes());
            z[12..14].copy_from_slice(&((3u16 << 8) | 45).to_le_bytes());
            z[14..16].copy_from_slice(&45u16.to_le_bytes());
            // disk numbers 16..24 = 0
            z[24..32].copy_from_slice(&count.to_le_bytes());
            z[32..40].copy_from_slice(&count.to_le_bytes());
            z[40..48].copy_from_slice(&cd_size.to_le_bytes());
            z[48..56].copy_from_slice(&cd_offset.to_le_bytes());
            self.inner.write_all(&z)?;
            self.offset += 56;

            let mut loc = [0u8; 20];
            loc[0..4].copy_from_slice(&0x0706_4b50u32.to_le_bytes());
            loc[8..16].copy_from_slice(&zip64_eocd_offset.to_le_bytes());
            loc[16..20].copy_from_slice(&1u32.to_le_bytes());
            self.inner.write_all(&loc)?;
            self.offset += 20;
        }

        let mut eocd = [0u8; 22];
        eocd[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
        let count16 = count.min(u16::MAX as u64) as u16;
        eocd[8..10].copy_from_slice(&count16.to_le_bytes());
        eocd[10..12].copy_from_slice(&count16.to_le_bytes());
        eocd[12..16].copy_from_slice(
            &(if cd_size >= 0xFFFF_FFFF {
                u32::MAX
            } else {
                cd_size as u32
            })
            .to_le_bytes(),
        );
        eocd[16..20].copy_from_slice(
            &(if cd_offset >= 0xFFFF_FFFF {
                u32::MAX
            } else {
                cd_offset as u32
            })
            .to_le_bytes(),
        );
        let clen = self.comment.len().min(u16::MAX as usize);
        eocd[20..22].copy_from_slice(&(clen as u16).to_le_bytes());
        self.inner.write_all(&eocd)?;
        self.inner.write_all(&self.comment[..clen])?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write + Seek> Write for ZipStreamWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.offset += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

thread_local! {
    static LIBDEFLATE_TLS: std::cell::RefCell<Option<(i32, libdeflater::Compressor)>> =
        const { std::cell::RefCell::new(None) };
}

/// Compress a buffer with a thread-local libdeflate compressor (reused across files on
/// the same Rayon worker to avoid per-entry context allocations).
fn libdeflate_compress(raw: &[u8], level: i64) -> HyperResult<Vec<u8>> {
    let lvl_int = level.clamp(1, 12) as i32;
    LIBDEFLATE_TLS.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map(|(l, _)| *l) != Some(lvl_int) {
            let lvl = libdeflater::CompressionLvl::new(lvl_int).unwrap_or_default();
            *slot = Some((lvl_int, libdeflater::Compressor::new(lvl)));
        }
        let compressor = &mut slot.as_mut().unwrap().1;
        let bound = compressor.deflate_compress_bound(raw.len());
        let mut out = vec![0u8; bound];
        let n = compressor
            .deflate_compress(raw, &mut out)
            .map_err(|e| HyperError::Codec(format!("libdeflate compress failed: {e}")))?;
        out.truncate(n);
        Ok(out)
    })
}

/// Compress one 1..4 MiB chunk of a pigz-style Deflate stream. Non-final chunks end
/// with a Sync flush (byte-aligned, BFINAL=0) so the next chunk's fresh raw Deflate
/// stream continues the same bit stream using the previous 32 KiB as preset dictionary.
pub(crate) fn deflate_raw_chunk(
    input: &[u8],
    level: u32,
    dict: Option<&[u8]>,
    is_last: bool,
) -> HyperResult<Vec<u8>> {
    let mut comp = flate2::Compress::new(flate2::Compression::new(level.min(9)), false);
    if let Some(d) = dict {
        if !d.is_empty() {
            comp.set_dictionary(d)
                .map_err(|e| HyperError::Codec(format!("deflate set_dictionary failed: {e}")))?;
        }
    }
    let flush = if is_last {
        flate2::FlushCompress::Finish
    } else {
        flate2::FlushCompress::Sync
    };
    let mut out = Vec::with_capacity(input.len() + input.len() / 8 + 4096);
    let mut consumed = 0usize;
    loop {
        if out.capacity() == out.len() {
            out.reserve(input.len() - consumed + 64 * 1024);
        }
        let in_before = comp.total_in();
        let out_before = comp.total_out();
        let status = comp
            .compress_vec(&input[consumed..], &mut out, flush)
            .map_err(|e| HyperError::Codec(format!("deflate chunk failed: {e}")))?;
        consumed += (comp.total_in() - in_before) as usize;
        let wrote = (comp.total_out() - out_before) as usize;
        if is_last {
            if status == flate2::Status::StreamEnd {
                break;
            }
            if status == flate2::Status::BufError && wrote == 0 {
                return Err(HyperError::Codec("deflate finish stalled".into()));
            }
        } else if consumed == input.len() {
            if status == flate2::Status::Ok && out.len() < out.capacity() {
                break;
            }
            if status == flate2::Status::BufError && wrote == 0 {
                break;
            }
        }
    }
    Ok(out)
}

/// Raw compressed output from a parallel worker: pure codec bitstream + entry
/// metadata (no single-entry ZIP envelope).
pub(super) struct CompressedZipChunk {
    pub raw_size: u64,
    pub crc32: u32,
    pub method: u16,
    pub version_needed: u16,
    pub dos_time: u16,
    pub dos_date: u16,
    pub comp: Vec<u8>,
}

/// Compress a small/medium file into a raw compressed stream (`comp` holds only the
/// Deflate/Stored/Zstd/BZip2 payload bytes, never a standalone ZIP container). The main
/// writer thread writes LFH + `comp` directly via `ZipStreamWriter`.
pub(super) fn compress_single_zip_chunk(
    item: &InputFile,
    opts: &CompressOptions,
    cancel: &CancelToken,
) -> HyperResult<CompressedZipChunk> {
    cancel.check()?;
    let mut src = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
    let dt = if opts.privacy_mode {
        zip::DateTime::default()
    } else {
        file_modified_to_zip_datetime(&src)
    };
    let mut raw_data = Vec::with_capacity(item.size.min(PARALLEL_ZIP_MAX_FILE_BYTES) as usize);
    src.read_to_end(&mut raw_data)?;

    let sample = if opts.smart_store && opts.codec != CodecChoice::Store && !raw_data.is_empty() {
        Some(&raw_data[..raw_data.len().min(4096)])
    } else {
        None
    };
    let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);

    let (dos_time, dos_date) = zip_datetime_to_dos(dt);
    let crc32 = crc32fast::hash(&raw_data);
    let uncomp_size = raw_data.len() as u64;

    let (method_id, version_needed, comp) = match method {
        CompressionMethod::Deflated if uncomp_size < 0xFFFF_FFFF => (
            8u16,
            20u16,
            libdeflate_compress(&raw_data, level.unwrap_or(6))?,
        ),
        CompressionMethod::Stored => (0u16, 10u16, raw_data),
        CompressionMethod::Zstd if uncomp_size < 0xFFFF_FFFF => (
            93u16,
            45u16,
            zstd::bulk::compress(&raw_data, level.unwrap_or(9).clamp(1, 22) as i32)
                .map_err(|e| HyperError::Codec(format!("zstd parallel compress failed: {e}")))?,
        ),
        CompressionMethod::Bzip2 => {
            let mut enc = bzip2::write::BzEncoder::new(
                Vec::new(),
                bzip2::Compression::new(level.unwrap_or(6).clamp(1, 9) as u32),
            );
            enc.write_all(&raw_data)?;
            let out = enc
                .finish()
                .map_err(|e| HyperError::Codec(format!("bzip2 parallel finish failed: {e}")))?;
            (12u16, 46u16, out)
        }
        _ => {
            return Err(HyperError::Codec(format!(
                "Unsupported parallel ZIP method {method:?}"
            )));
        }
    };

    Ok(CompressedZipChunk {
        raw_size: uncomp_size,
        crc32,
        method: method_id,
        version_needed,
        dos_time,
        dos_date,
        comp,
    })
}

/// One ordered entry queued for a parallel batch: files are compressed in parallel
/// while directory entries ride along so archive entry order is preserved without
/// forcing a flush (input traversal interleaves directories between files).
pub(super) enum ZipBatchOp<'a> {
    File(&'a InputFile, String),
    Dir(&'a InputFile, String),
}

fn zip_dir_options(item: &InputFile, opts: &CompressOptions) -> SimpleFileOptions {
    let mut dir_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    if opts.privacy_mode {
        dir_opts = dir_opts
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o755);
    } else {
        dir_opts = dir_opts.last_modified_time(fs_modified_to_zip_datetime(&item.disk_path));
    }
    dir_opts
}

fn write_zip_dir_entry<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    item: &InputFile,
    arc_name: &str,
    opts: &CompressOptions,
) -> HyperResult<()> {
    let dir_name = if arc_name.ends_with('/') {
        arc_name.to_string()
    } else {
        format!("{arc_name}/")
    };
    writer
        .add_directory(dir_name, zip_dir_options(item, opts))
        .map_err(|e| HyperError::Codec(format!("ZIP add_directory failed: {e}")))?;
    Ok(())
}

/// Flush a batch of parallel-eligible entries: compress in parallel across the hybrid P/E-core
/// Rayon pool, then write LFH + raw compressed streams sequentially into `writer` and
/// record Central Directory entries in memory (zero wrapper parsing or recompression).
#[allow(clippy::too_many_arguments)]
pub(super) fn flush_parallel_zip_batch(
    batch: &mut Vec<ZipBatchOp>,
    writer: &mut ZipStreamWriter<BufWriter<File>>,
    pool: &rayon::ThreadPool,
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
    start: &Instant,
    total_entries: usize,
    total_bytes: u64,
    processed_bytes: &mut u64,
) -> HyperResult<()> {
    if batch.is_empty() {
        return Ok(());
    }
    type ChunkResult = HyperResult<CompressedZipChunk>;
    let ops_buf: Vec<ZipBatchOp> = std::mem::take(batch);
    let n_files = ops_buf
        .iter()
        .filter(|op| matches!(op, ZipBatchOp::File(..)))
        .count();
    let mut slots: Vec<Option<ChunkResult>> = (0..n_files).map(|_| None).collect();
    let (tx, rx) = crossbeam_channel::unbounded::<(usize, ChunkResult)>();

    // Compress on the Rayon pool while the calling thread writes ready entries in order.
    let base_processed = *processed_bytes;
    let parallel_done_bytes = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let parallel_done_files = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let parallel_last_emit = std::sync::Arc::new(std::sync::Mutex::new(None::<Instant>));
    pool.scope(|rayon_scope| -> HyperResult<()> {
        let mut slot = 0usize;
        for op in &ops_buf {
            if let ZipBatchOp::File(item, _) = op {
                let tx = tx.clone();
                let item = *item;
                let done_bytes = std::sync::Arc::clone(&parallel_done_bytes);
                let done_files = std::sync::Arc::clone(&parallel_done_files);
                let last_emit = std::sync::Arc::clone(&parallel_last_emit);
                let arc_name_owned = match op {
                    ZipBatchOp::File(_, name) => name.clone(),
                    ZipBatchOp::Dir(..) => unreachable!(),
                };
                rayon_scope.spawn(move |_| {
                    let res = compress_single_zip_chunk(item, opts, cancel);
                    if res.is_ok() {
                        if let Some(cb) = progress {
                            let finished_bytes = done_bytes
                                .fetch_add(item.size, std::sync::atomic::Ordering::Relaxed)
                                + item.size;
                            let finished_files =
                                done_files.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                            let now = Instant::now();
                            let mut due = finished_files == n_files;
                            if !due {
                                let mut guard = last_emit.lock().unwrap();
                                let window = match *guard {
                                    None => true,
                                    Some(t) => {
                                        now.duration_since(t)
                                            >= crate::progress::PROGRESS_EMIT_INTERVAL
                                    }
                                };
                                if window {
                                    *guard = Some(now);
                                    due = true;
                                }
                            } else {
                                *last_emit.lock().unwrap() = Some(now);
                            }
                            if due {
                                let processed_bytes = base_processed.saturating_add(finished_bytes);
                                let elapsed = start.elapsed().as_secs_f64().max(0.001);
                                cb(ProgressEvent {
                                    stage: "compress".to_string(),
                                    current_item: arc_name_owned,
                                    processed_entries: finished_files.min(total_entries),
                                    total_entries,
                                    processed_bytes,
                                    total_bytes,
                                    speed_bytes_per_sec: (processed_bytes as f64) / elapsed,
                                    percent: if total_bytes > 0 {
                                        (processed_bytes as f32 / total_bytes as f32 * 100.0)
                                            .min(100.0)
                                    } else {
                                        (finished_files as f32 / n_files.max(1) as f32 * 100.0)
                                            .min(100.0)
                                    },
                                    current_volume: 0,
                                    total_volumes: 0,
                                });
                            }
                        }
                    }
                    let _ = tx.send((slot, res));
                });
                slot += 1;
            }
        }
        drop(tx);

        let mut emitted_slot = 0usize;
        let mut op_idx = 0usize;
        while op_idx < ops_buf.len() {
            cancel.check()?;
            match &ops_buf[op_idx] {
                ZipBatchOp::Dir(item, arc_name) => {
                    writer.add_directory(item, arc_name, opts.privacy_mode)?;
                    op_idx += 1;
                }
                ZipBatchOp::File(_, arc_name) => {
                    if slots[emitted_slot].is_none() {
                        match rx.recv() {
                            Ok((done_slot, res)) => {
                                slots[done_slot] = Some(res);
                                continue;
                            }
                            Err(_) => {
                                return Err(HyperError::Codec("ZIP parallel batch aborted".into()));
                            }
                        }
                    }
                    let chunk = slots[emitted_slot].take().unwrap()?;
                    emitted_slot += 1;
                    op_idx += 1;
                    writer.write_raw_entry(
                        arc_name,
                        chunk.method,
                        chunk.version_needed,
                        chunk.dos_time,
                        chunk.dos_date,
                        chunk.crc32,
                        &chunk.comp,
                        chunk.raw_size,
                    )?;
                    *processed_bytes += chunk.raw_size;
                }
            }
        }
        Ok(())
    })
}

/// Compress one large file's chunks as independent standard Zstd frames in parallel
/// and stream them directly into the target ZIP entry (no temporary ZIP file).
#[allow(clippy::too_many_arguments)]
pub(super) fn write_mt_zstd_stream(
    writer: &mut ZipStreamWriter<BufWriter<File>>,
    item: &InputFile,
    arc_name: &str,
    level: i64,
    threads: u32,
    core_mode: hyperzip_win::cpu::CoreMode,
    privacy_mode: bool,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
    start: Instant,
    entry_index: usize,
    total_entries: usize,
    base_processed_bytes: u64,
    total_bytes: u64,
) -> HyperResult<()> {
    let (dos_time, dos_date) = if privacy_mode {
        zip_datetime_to_dos(zip::DateTime::default())
    } else {
        zip_datetime_to_dos(fs_modified_to_zip_datetime(&item.disk_path))
    };
    let state = writer.begin_stream_entry(arc_name, 93, 45, dos_time, dos_date, item.size)?;

    let mut src = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
    let n_chunks = item.size.div_ceil(MT_ZSTD_CHUNK_BYTES as u64).max(1) as usize;
    let workers = (threads as usize).clamp(1, 8).min(n_chunks).max(1);
    let pool = build_hybrid_thread_pool(Some(workers), core_mode)?;
    let lv = level.clamp(1, 22) as i32;

    let mut crc = crc32fast::Hasher::new();
    let mut last_emit = None::<Instant>;
    let mut file_read = 0u64;
    let mut next_chunk = 0usize;
    while next_chunk < n_chunks {
        cancel.check()?;
        let batch = workers.min(n_chunks - next_chunk);
        let mut inputs = Vec::with_capacity(batch);
        for _ in 0..batch {
            let mut chunk = vec![0u8; MT_ZSTD_CHUNK_BYTES];
            let mut filled = 0usize;
            while filled < chunk.len() {
                let n = src.read(&mut chunk[filled..])?;
                if n == 0 {
                    break;
                }
                filled += n;
                crc.update(&chunk[filled - n..filled]);
                file_read += n as u64;
            }
            chunk.truncate(filled);
            inputs.push(chunk);
            crate::progress::emit_streaming_progress(
                progress,
                &mut last_emit,
                "compress",
                arc_name,
                entry_index,
                total_entries,
                base_processed_bytes.saturating_add(file_read),
                total_bytes,
                start,
            );
        }
        let compressed: Vec<HyperResult<Vec<u8>>> = pool.install(|| {
            inputs
                .par_iter()
                .map(|c| {
                    zstd::bulk::compress(c, lv)
                        .map_err(|e| HyperError::Codec(format!("zstd chunk failed: {e}")))
                })
                .collect()
        });
        for c in compressed {
            writer.write_payload(&c?)?;
        }
        next_chunk += batch;
    }
    drop(src);

    writer.finish_stream_entry(state, arc_name, crc.finalize(), file_read)?;
    Ok(())
}

/// Pigz-style parallel Deflate for a single large file streamed directly into the
/// target ZIP entry: 4 MiB chunks compressed in parallel with 32 KiB preset-dictionary
/// carry-over and byte-aligned Sync flush on non-final chunks, forming ONE standard
/// Deflate stream (no temporary ZIP file, no `raw_copy_file`).
#[allow(clippy::too_many_arguments)]
pub(super) fn write_mt_deflate_stream(
    writer: &mut ZipStreamWriter<BufWriter<File>>,
    item: &InputFile,
    arc_name: &str,
    level: i64,
    threads: u32,
    core_mode: hyperzip_win::cpu::CoreMode,
    privacy_mode: bool,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
    start: Instant,
    entry_index: usize,
    total_entries: usize,
    base_processed_bytes: u64,
    total_bytes: u64,
) -> HyperResult<()> {
    let (dos_time, dos_date) = if privacy_mode {
        zip_datetime_to_dos(zip::DateTime::default())
    } else {
        zip_datetime_to_dos(fs_modified_to_zip_datetime(&item.disk_path))
    };
    let state = writer.begin_stream_entry(arc_name, 8, 20, dos_time, dos_date, item.size)?;

    let mut src = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
    let n_chunks = item.size.div_ceil(MT_DEFLATE_CHUNK_BYTES as u64).max(1) as usize;
    let workers = (threads as usize).clamp(1, 8).min(n_chunks).max(1);
    let pool = build_hybrid_thread_pool(Some(workers), core_mode)?;
    let lv = level.clamp(1, 9) as u32;

    let mut crc = crc32fast::Hasher::new();
    let mut last_emit = None::<Instant>;
    let mut file_read = 0u64;
    let mut next_chunk = 0usize;
    let mut prev_tail: Vec<u8> = Vec::new();

    while next_chunk < n_chunks {
        cancel.check()?;
        let batch = workers.min(n_chunks - next_chunk);
        let mut inputs: Vec<Vec<u8>> = Vec::with_capacity(batch);
        for _ in 0..batch {
            let mut chunk = vec![0u8; MT_DEFLATE_CHUNK_BYTES];
            let mut filled = 0usize;
            while filled < chunk.len() {
                let n = src.read(&mut chunk[filled..])?;
                if n == 0 {
                    break;
                }
                filled += n;
                crc.update(&chunk[filled - n..filled]);
                file_read += n as u64;
            }
            chunk.truncate(filled);
            inputs.push(chunk);
            crate::progress::emit_streaming_progress(
                progress,
                &mut last_emit,
                "compress",
                arc_name,
                entry_index,
                total_entries,
                base_processed_bytes.saturating_add(file_read),
                total_bytes,
                start,
            );
        }

        let batch_start = next_chunk;
        let prev_tail_ref = &prev_tail;
        let compressed: Vec<HyperResult<Vec<u8>>> = pool.install(|| {
            inputs
                .par_iter()
                .enumerate()
                .map(|(j, c)| {
                    let idx = batch_start + j;
                    let is_last = idx + 1 == n_chunks;
                    let dict: Option<&[u8]> = if idx == 0 {
                        None
                    } else if j == 0 {
                        Some(prev_tail_ref.as_slice())
                    } else {
                        let prev = &inputs[j - 1];
                        let tail_start = prev.len().saturating_sub(DEFLATE_WINDOW_BYTES);
                        Some(&prev[tail_start..])
                    };
                    deflate_raw_chunk(c, lv, dict, is_last)
                })
                .collect()
        });

        if let Some(last_chunk) = inputs.last() {
            let tail_start = last_chunk.len().saturating_sub(DEFLATE_WINDOW_BYTES);
            prev_tail.clear();
            prev_tail.extend_from_slice(&last_chunk[tail_start..]);
        }
        for c in compressed {
            writer.write_payload(&c?)?;
        }
        next_chunk += batch;
    }
    drop(src);

    writer.finish_stream_entry(state, arc_name, crc.finalize(), file_read)?;
    Ok(())
}

/// Create a new `.zip` archive from collected `InputFile`s.
///
/// Unencrypted archives use a lightweight `ZipStreamWriter` that streams raw
/// compressed payloads straight into the target archive while accumulating the
/// Central Directory in memory. Small/medium Deflate files (≤ 16 MiB) compress on a
/// hybrid P/E-core Rayon pool with reusable thread-local `libdeflate` compressors;
/// large Deflate (≥ 16 MiB, pigz-style stitched stream) and large Zstd (≥ 16 MiB,
/// 8 MiB multi-frame) entries stream chunk-parallel directly into the entry without
/// temporary ZIP files. Encrypted archives keep `ZipWriter` AES streaming.
pub fn create_zip(
    output_path: &Path,
    files: &[InputFile],
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<u64> {
    let has_password = opts.password.as_deref().is_some_and(|p| !p.is_empty());
    if has_password {
        return create_zip_encrypted(output_path, files, opts, cancel, progress);
    }

    let start = Instant::now();
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let out_file = File::create(output_path)?;
    let mut writer = ZipStreamWriter::new(BufWriter::with_capacity(1024 * 1024, out_file));

    if let Some(ref c) = opts.comment {
        writer.set_comment(c.as_str());
    }

    let total_entries = files.len();
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let mut processed_bytes = 0u64;
    let mut io_buf = vec![0u8; 512 * 1024];

    let file_count = files.iter().filter(|f| !f.is_dir).count();
    let parallel_pool = if file_count >= 4 {
        build_hybrid_thread_pool(opts.threads, opts.core_mode).ok()
    } else {
        None
    };
    let mt_threads: u32 = opts
        .threads
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
        })
        .clamp(1, 64) as u32;
    let mut batch: Vec<ZipBatchOp> = Vec::with_capacity(PARALLEL_ZIP_BATCH_FILES);
    let mut batch_files = 0usize;
    let mut batch_bytes = 0u64;

    for (idx, item) in files.iter().enumerate() {
        cancel.check()?;
        let arc_name = item.archive_path.replace('\\', "/");

        if item.is_dir {
            if parallel_pool.is_some() {
                batch.push(ZipBatchOp::Dir(item, arc_name));
            } else {
                writer.add_directory(item, &arc_name, opts.privacy_mode)?;
            }
            continue;
        }

        // Queue eligible small/medium files into the parallel batch.
        if let Some(ref pool) = parallel_pool {
            if item.size <= PARALLEL_ZIP_MAX_FILE_BYTES {
                batch.push(ZipBatchOp::File(item, arc_name));
                batch_files += 1;
                batch_bytes = batch_bytes.saturating_add(item.size);
                if batch_files >= PARALLEL_ZIP_BATCH_FILES
                    || batch_bytes >= PARALLEL_ZIP_BATCH_BYTES
                {
                    flush_parallel_zip_batch(
                        &mut batch,
                        &mut writer,
                        pool,
                        opts,
                        cancel,
                        progress,
                        &start,
                        total_entries,
                        total_bytes,
                        &mut processed_bytes,
                    )?;
                    batch_files = 0;
                    batch_bytes = 0;
                }
                continue;
            } else {
                flush_parallel_zip_batch(
                    &mut batch,
                    &mut writer,
                    pool,
                    opts,
                    cancel,
                    progress,
                    &start,
                    total_entries,
                    total_bytes,
                    &mut processed_bytes,
                )?;
                batch_files = 0;
                batch_bytes = 0;
            }
        }

        let mut src = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
        let first_read = if opts.smart_store && opts.codec != CodecChoice::Store {
            src.read(&mut io_buf)?
        } else {
            0
        };
        let sample = if first_read > 0 {
            Some(&io_buf[..first_read.min(4096)])
        } else {
            None
        };
        let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);

        let mt_zstd_eligible = opts.zip_mt_zstd
            && method == CompressionMethod::Zstd
            && level.is_some()
            && item.size >= LARGE_FILE_MT_ZSTD_MIN_BYTES
            && item.size < (u32::MAX as u64).saturating_sub(4 * 1024 * 1024)
            && mt_threads > 1;

        let mt_deflate_eligible = opts.zip_mt_zstd
            && method == CompressionMethod::Deflated
            && level.is_some()
            && item.size >= LARGE_FILE_MT_DEFLATE_MIN_BYTES
            && item.size < (u32::MAX as u64).saturating_sub(4 * 1024 * 1024)
            && mt_threads > 1;

        if mt_deflate_eligible {
            write_mt_deflate_stream(
                &mut writer,
                item,
                &arc_name,
                level.unwrap_or(6),
                mt_threads,
                opts.core_mode,
                opts.privacy_mode,
                cancel,
                progress,
                start,
                idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
            )?;
            processed_bytes += item.size;
        } else if mt_zstd_eligible {
            write_mt_zstd_stream(
                &mut writer,
                item,
                &arc_name,
                level.unwrap_or(3),
                mt_threads,
                opts.core_mode,
                opts.privacy_mode,
                cancel,
                progress,
                start,
                idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
            )?;
            processed_bytes += item.size;
        } else {
            // Sequential streaming fallback for large files, incompressible
            // smart-store switches, and non-parallel codecs — written straight into
            // the archive with LFH size/CRC patch-up at entry end.
            let (dos_time, dos_date) = if opts.privacy_mode {
                zip_datetime_to_dos(zip::DateTime::default())
            } else {
                zip_datetime_to_dos(fs_modified_to_zip_datetime(&item.disk_path))
            };
            let method_id: u16 = match method {
                CompressionMethod::Stored => 0,
                CompressionMethod::Deflated => 8,
                CompressionMethod::Bzip2 => 12,
                CompressionMethod::Zstd => 93,
                other => {
                    return Err(HyperError::Codec(format!(
                        "Unsupported ZIP streaming method {other:?}"
                    )));
                }
            };
            let version_needed = zip_version_needed(method_id);
            let state = writer.begin_stream_entry(
                &arc_name,
                method_id,
                version_needed,
                dos_time,
                dos_date,
                item.size,
            )?;

            let mut crc = crc32fast::Hasher::new();
            let mut last_stream_emit = None::<Instant>;
            // Explicit branches yield the uncompressed byte total and release the
            // encoder's borrow of `writer` before the LFH patch + CD record append.
            let uncomp_total: u64 = match method {
                CompressionMethod::Stored => write_plain_fallback(
                    &mut writer,
                    &mut src,
                    first_read,
                    &mut io_buf,
                    &mut crc,
                    &mut processed_bytes,
                    progress,
                    &mut last_stream_emit,
                    &arc_name,
                    idx,
                    total_entries,
                    total_bytes,
                    &start,
                    cancel,
                )?,
                CompressionMethod::Deflated => {
                    let mut enc = flate2::write::DeflateEncoder::new(
                        &mut writer,
                        flate2::Compression::new(level.unwrap_or(6).clamp(0, 9) as u32),
                    );
                    let uncomp = write_plain_fallback(
                        &mut enc,
                        &mut src,
                        first_read,
                        &mut io_buf,
                        &mut crc,
                        &mut processed_bytes,
                        progress,
                        &mut last_stream_emit,
                        &arc_name,
                        idx,
                        total_entries,
                        total_bytes,
                        &start,
                        cancel,
                    )?;
                    enc.finish()?;
                    uncomp
                }
                CompressionMethod::Zstd => {
                    let mut enc = zstd::stream::write::Encoder::new(
                        &mut writer,
                        level.unwrap_or(9).clamp(1, 22) as i32,
                    )
                    .map_err(|e| HyperError::Codec(format!("ZIP zstd init failed: {e}")))?;
                    let uncomp = write_plain_fallback(
                        &mut enc,
                        &mut src,
                        first_read,
                        &mut io_buf,
                        &mut crc,
                        &mut processed_bytes,
                        progress,
                        &mut last_stream_emit,
                        &arc_name,
                        idx,
                        total_entries,
                        total_bytes,
                        &start,
                        cancel,
                    )?;
                    enc.finish()?;
                    uncomp
                }
                CompressionMethod::Bzip2 => {
                    let mut enc = bzip2::write::BzEncoder::new(
                        &mut writer,
                        bzip2::Compression::new(level.unwrap_or(6).clamp(1, 9) as u32),
                    );
                    let uncomp = write_plain_fallback(
                        &mut enc,
                        &mut src,
                        first_read,
                        &mut io_buf,
                        &mut crc,
                        &mut processed_bytes,
                        progress,
                        &mut last_stream_emit,
                        &arc_name,
                        idx,
                        total_entries,
                        total_bytes,
                        &start,
                        cancel,
                    )?;
                    enc.finish()?;
                    uncomp
                }
                other => {
                    return Err(HyperError::Codec(format!(
                        "Unsupported ZIP streaming method {other:?}"
                    )));
                }
            };
            writer.finish_stream_entry(state, &arc_name, crc.finalize(), uncomp_total)?;
        }

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "compress".to_string(),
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

    if let Some(ref pool) = parallel_pool {
        flush_parallel_zip_batch(
            &mut batch,
            &mut writer,
            pool,
            opts,
            cancel,
            progress,
            &start,
            total_entries,
            total_bytes,
            &mut processed_bytes,
        )?;
    }

    let mut finished = writer
        .finish()
        .map_err(|e| HyperError::Codec(format!("ZIP finish failed: {e}")))?;
    finished.flush()?;
    Ok(finished.get_ref().metadata()?.len())
}

#[allow(clippy::too_many_arguments)]
fn write_plain_fallback<W: Write>(
    sink: &mut W,
    src: &mut File,
    first_read: usize,
    io_buf: &mut [u8],
    crc: &mut crc32fast::Hasher,
    processed_bytes: &mut u64,
    progress: Option<&ProgressCallback>,
    last_emit: &mut Option<Instant>,
    arc_name: &str,
    idx: usize,
    total_entries: usize,
    total_bytes: u64,
    start: &Instant,
    cancel: &CancelToken,
) -> HyperResult<u64> {
    let mut uncomp_total = 0u64;
    if first_read > 0 {
        sink.write_all(&io_buf[..first_read])?;
        crc.update(&io_buf[..first_read]);
        uncomp_total += first_read as u64;
        *processed_bytes += first_read as u64;
    }
    loop {
        cancel.check()?;
        let n = src.read(io_buf)?;
        if n == 0 {
            break;
        }
        sink.write_all(&io_buf[..n])?;
        crc.update(&io_buf[..n]);
        uncomp_total += n as u64;
        *processed_bytes += n as u64;
        crate::progress::emit_streaming_progress(
            progress,
            last_emit,
            "compress",
            arc_name,
            idx + 1,
            total_entries,
            *processed_bytes,
            total_bytes,
            *start,
        );
    }
    Ok(uncomp_total)
}

/// Legacy `ZipWriter` path for password-protected (AES-256) archives, which must
/// produce encryption headers and extra fields.
fn create_zip_encrypted(
    output_path: &Path,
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
    let mut writer = ZipWriter::new(BufWriter::with_capacity(1024 * 1024, out_file));

    if let Some(ref c) = opts.comment {
        writer.set_comment(c.as_str());
    }

    let total_entries = files.len();
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let mut processed_bytes = 0u64;
    let mut io_buf = vec![0u8; 512 * 1024];

    for (idx, item) in files.iter().enumerate() {
        cancel.check()?;
        let arc_name = item.archive_path.replace('\\', "/");

        if item.is_dir {
            write_zip_dir_entry(&mut writer, item, &arc_name, opts)?;
            continue;
        }

        let mut src = hyperzip_win::fs_io::open_sequential_read(&item.disk_path)?;
        let first_read = if opts.smart_store && opts.codec != CodecChoice::Store {
            src.read(&mut io_buf)?
        } else {
            0
        };
        let sample = if first_read > 0 {
            Some(&io_buf[..first_read.min(4096)])
        } else {
            None
        };
        let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);

        let mut fopts = zip::write::FileOptions::<'_, zip::write::ExtendedFileOptions>::default()
            .compression_method(method)
            .large_file(item.size >= 0xFFFF_FFFF);
        if opts.privacy_mode {
            fopts = fopts
                .last_modified_time(zip::DateTime::default())
                .unix_permissions(0o644);
        } else {
            fopts = fopts.last_modified_time(fs_modified_to_zip_datetime(&item.disk_path));
        }
        if let Some(lv) = level {
            fopts = fopts.compression_level(Some(lv));
        }
        if let Some(ref pwd) = opts.password {
            if !pwd.is_empty() {
                fopts = fopts.with_aes_encryption(zip::AesMode::Aes256, pwd);
            }
        }

        writer
            .start_file(&arc_name, fopts)
            .map_err(|e| HyperError::Codec(format!("ZIP start_file failed: {e}")))?;

        if first_read > 0 {
            writer.write_all(&io_buf[..first_read])?;
            processed_bytes += first_read as u64;
        }
        let mut last_stream_emit = None::<Instant>;
        loop {
            cancel.check()?;
            let n = src.read(&mut io_buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&io_buf[..n])?;
            processed_bytes += n as u64;
            crate::progress::emit_streaming_progress(
                progress,
                &mut last_stream_emit,
                "compress",
                &arc_name,
                idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
                start,
            );
        }

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "compress".to_string(),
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

    let mut finished = writer
        .finish()
        .map_err(|e| HyperError::Codec(format!("ZIP finish failed: {e}")))?;
    finished.flush()?;
    Ok(finished.get_ref().metadata()?.len())
}
