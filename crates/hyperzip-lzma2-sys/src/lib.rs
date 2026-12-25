//! Safe Rust wrapper around the official Public Domain LZMA SDK 26.00
//! (`Lzma2Enc` with `LzFindMt` + `MtCoder`, and `Lzma2Dec`).

use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const SZ_OK: i32 = 0;
const PIPE_BUF_CAP: usize = 4 * 1024 * 1024;
const DEC_IN_BUF: usize = 64 * 1024;

type HzReadFn =
    extern "C" fn(ctx: *mut c_void, buf: *mut u8, max_len: usize, err: *mut i32) -> usize;
type HzWriteFn =
    extern "C" fn(ctx: *mut c_void, buf: *const u8, len: usize, err: *mut i32) -> usize;

#[repr(C)]
struct HzLzma2Dec {
    _private: [u8; 0],
}

extern "C" {
    fn hz_lzma2_enc_prop(
        level: u32,
        dict_size: u32,
        threads: u32,
        block_size: u64,
        out_prop: *mut u8,
    ) -> i32;

    fn hz_lzma2_encode_stream(
        level: u32,
        dict_size: u32,
        threads: u32,
        block_size: u64,
        read_fn: HzReadFn,
        read_ctx: *mut c_void,
        write_fn: HzWriteFn,
        write_ctx: *mut c_void,
        cancel_flag: *const u8,
        out_prop: *mut u8,
    ) -> i32;

    fn hz_lzma2_dec_create(prop: u8, out_err: *mut i32) -> *mut HzLzma2Dec;
    fn hz_lzma2_dec_destroy(dec: *mut HzLzma2Dec);
    fn hz_lzma2_dec_decode(
        dec: *mut HzLzma2Dec,
        dst: *mut u8,
        dst_len: *mut usize,
        src: *mut u8,
        src_len: *mut usize,
        out_status: *mut i32,
    ) -> i32;
}

/// Compute the 1-byte LZMA2 dictionary property for the given encoder settings.
pub fn lzma2_enc_prop(level: u32, dict_size: u32, threads: u32, block_size: u64) -> io::Result<u8> {
    let mut prop = 0u8;
    let res = unsafe { hz_lzma2_enc_prop(level, dict_size, threads, block_size, &mut prop) };
    if res != SZ_OK {
        return Err(io::Error::other(format!("LZMA2 prop error code {res}")));
    }
    Ok(prop)
}

#[derive(Default)]
struct PipeInner {
    in_buf: Vec<u8>,
    in_pos: usize,
    in_eof: bool,
    out_buf: Vec<u8>,
    out_pos: usize,
    enc_done: bool,
    aborted: bool,
    enc_err: Option<i32>,
}

struct Pipe {
    inner: Mutex<PipeInner>,
    cv: Condvar,
    cancel: Option<Arc<AtomicBool>>,
}

impl Pipe {
    fn new(cancel: Option<Arc<AtomicBool>>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(PipeInner::default()),
            cv: Condvar::new(),
            cancel,
        })
    }

    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|f| f.load(Ordering::Relaxed))
    }

    fn abort(&self) {
        if let Ok(mut st) = self.inner.lock() {
            st.aborted = true;
            st.in_eof = true;
            self.cv.notify_all();
        }
    }

    fn compact_in(st: &mut PipeInner) {
        if st.in_pos > 0 && (st.in_pos == st.in_buf.len() || st.in_pos >= 64 * 1024) {
            st.in_buf.drain(..st.in_pos);
            st.in_pos = 0;
        }
    }

    fn compact_out(st: &mut PipeInner) {
        if st.out_pos > 0 && (st.out_pos == st.out_buf.len() || st.out_pos >= 64 * 1024) {
            st.out_buf.drain(..st.out_pos);
            st.out_pos = 0;
        }
    }
}

extern "C" fn pipe_read_cb(ctx: *mut c_void, buf: *mut u8, max_len: usize, err: *mut i32) -> usize {
    let pipe = unsafe { &*(ctx as *const Pipe) };
    let mut st = match pipe.inner.lock() {
        Ok(g) => g,
        Err(_) => {
            unsafe { *err = 1 };
            return 0;
        }
    };
    loop {
        if st.aborted || pipe.is_cancelled() {
            unsafe { *err = 2 };
            return 0;
        }
        let avail = st.in_buf.len() - st.in_pos;
        if avail > 0 {
            let n = avail.min(max_len);
            unsafe {
                std::ptr::copy_nonoverlapping(st.in_buf.as_ptr().add(st.in_pos), buf, n);
            }
            st.in_pos += n;
            Pipe::compact_in(&mut st);
            pipe.cv.notify_all();
            return n;
        }
        if st.in_eof {
            return 0;
        }
        st = match pipe.cv.wait_timeout(st, Duration::from_millis(20)) {
            Ok((g, _)) => g,
            Err(_) => {
                unsafe { *err = 1 };
                return 0;
            }
        };
    }
}

extern "C" fn pipe_write_cb(ctx: *mut c_void, buf: *const u8, len: usize, err: *mut i32) -> usize {
    let pipe = unsafe { &*(ctx as *const Pipe) };
    let mut st = match pipe.inner.lock() {
        Ok(g) => g,
        Err(_) => {
            unsafe { *err = 1 };
            return 0;
        }
    };
    let mut written = 0usize;
    while written < len {
        if st.aborted || pipe.is_cancelled() {
            unsafe { *err = 2 };
            return written;
        }
        let used = st.out_buf.len() - st.out_pos;
        if used < PIPE_BUF_CAP {
            let space = PIPE_BUF_CAP - used;
            let n = space.min(len - written);
            let slice = unsafe { std::slice::from_raw_parts(buf.add(written), n) };
            st.out_buf.extend_from_slice(slice);
            written += n;
            pipe.cv.notify_all();
        } else {
            st = match pipe.cv.wait_timeout(st, Duration::from_millis(20)) {
                Ok((g, _)) => g,
                Err(_) => {
                    unsafe { *err = 1 };
                    return written;
                }
            };
        }
    }
    written
}

/// Streaming LZMA2 encoder backed by the official LZMA SDK 26.00 C encoder (`LzFindMt` + `MtCoder`).
///
/// Works with any `W: Write` (does not require `W: Send`) and bounds extra memory to ~8 MiB.
pub struct Lzma2Encoder<W: Write> {
    inner: Option<W>,
    pipe: Arc<Pipe>,
    handle: Option<JoinHandle<()>>,
    prop: u8,
    finished: bool,
}

impl<W: Write> Lzma2Encoder<W> {
    pub fn new(
        inner: W,
        level: u32,
        dict_size: u32,
        threads: u32,
        block_size: u64,
        cancel: Option<Arc<AtomicBool>>,
    ) -> io::Result<Self> {
        let prop = lzma2_enc_prop(level, dict_size, threads, block_size)?;
        let pipe = Pipe::new(cancel);
        let pipe_bg = Arc::clone(&pipe);

        let handle = std::thread::Builder::new()
            .name("hyperzip-lzma2-enc".into())
            .spawn(move || {
                let mut out_prop = 0u8;
                let ctx_ptr = Arc::as_ptr(&pipe_bg) as *mut c_void;
                let cancel_ptr = pipe_bg
                    .cancel
                    .as_ref()
                    .map(|f| Arc::as_ptr(f) as *const u8)
                    .unwrap_or(std::ptr::null());
                let res = unsafe {
                    hz_lzma2_encode_stream(
                        level,
                        dict_size,
                        threads,
                        block_size,
                        pipe_read_cb,
                        ctx_ptr,
                        pipe_write_cb,
                        ctx_ptr,
                        cancel_ptr,
                        &mut out_prop,
                    )
                };
                if let Ok(mut st) = pipe_bg.inner.lock() {
                    if res != SZ_OK && st.enc_err.is_none() {
                        st.enc_err = Some(res);
                    }
                    st.enc_done = true;
                    pipe_bg.cv.notify_all();
                }
            })?;

        Ok(Self {
            inner: Some(inner),
            pipe,
            handle: Some(handle),
            prop,
            finished: false,
        })
    }

    pub fn properties(&self) -> u8 {
        self.prop
    }

    fn cancelled(&self) -> Option<io::Error> {
        if self.pipe.is_cancelled() {
            self.pipe.abort();
            Some(io::Error::other("cancelled"))
        } else {
            None
        }
    }

    fn drain_output(&mut self, block_until_done: bool) -> io::Result<()> {
        let mut tmp = Vec::new();
        loop {
            if let Some(e) = self.cancelled() {
                return Err(e);
            }
            tmp.clear();
            let (done, err_opt) = {
                let mut st = self
                    .pipe
                    .inner
                    .lock()
                    .map_err(|_| io::Error::other("LZMA2 pipe lock poisoned"))?;
                let avail = st.out_buf.len() - st.out_pos;
                if avail > 0 {
                    tmp.extend_from_slice(&st.out_buf[st.out_pos..]);
                    st.out_pos = st.out_buf.len();
                    Pipe::compact_out(&mut st);
                    self.pipe.cv.notify_all();
                }
                (st.enc_done, st.enc_err)
            };

            if !tmp.is_empty() {
                if let Some(w) = self.inner.as_mut() {
                    w.write_all(&tmp)?;
                }
                continue;
            }

            if done {
                if let Some(code) = err_opt {
                    return Err(io::Error::other(format!("LZMA2 encode error code {code}")));
                }
                return Ok(());
            }

            if !block_until_done {
                return Ok(());
            }

            let st = self
                .pipe
                .inner
                .lock()
                .map_err(|_| io::Error::other("LZMA2 pipe lock poisoned"))?;
            if st.out_buf.len() == st.out_pos && !st.enc_done {
                drop(self.pipe.cv.wait_timeout(st, Duration::from_millis(20)));
            }
        }
    }

    /// Finish encoding, flush all remaining output, and return the underlying writer.
    pub fn finish(mut self) -> io::Result<W> {
        self.finished = true;
        {
            let mut st = self
                .pipe
                .inner
                .lock()
                .map_err(|_| io::Error::other("LZMA2 pipe lock poisoned"))?;
            st.in_eof = true;
            self.pipe.cv.notify_all();
        }
        let drain_res = self.drain_output(true);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        drain_res?;
        Ok(self.inner.take().expect("inner writer missing"))
    }
}

impl<W: Write> Write for Lzma2Encoder<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut pushed = 0usize;
        while pushed < buf.len() {
            if let Some(e) = self.cancelled() {
                return Err(e);
            }
            self.drain_output(false)?;
            let mut st = self
                .pipe
                .inner
                .lock()
                .map_err(|_| io::Error::other("LZMA2 pipe lock poisoned"))?;
            if st.enc_done {
                let code = st.enc_err.unwrap_or(-1);
                return Err(io::Error::other(format!("LZMA2 encoder stopped ({code})")));
            }
            let used = st.in_buf.len() - st.in_pos;
            if used < PIPE_BUF_CAP {
                let space = PIPE_BUF_CAP - used;
                let n = space.min(buf.len() - pushed);
                st.in_buf.extend_from_slice(&buf[pushed..pushed + n]);
                pushed += n;
                self.pipe.cv.notify_all();
            } else if st.out_buf.len() > st.out_pos {
                drop(st);
                continue;
            } else {
                drop(self.pipe.cv.wait_timeout(st, Duration::from_millis(20)));
            }
        }
        self.drain_output(false)?;
        Ok(pushed)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.drain_output(false)?;
        if let Some(w) = self.inner.as_mut() {
            w.flush()?;
        }
        Ok(())
    }
}

impl<W: Write> Drop for Lzma2Encoder<W> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut st) = self.pipe.inner.lock() {
                st.aborted = true;
                st.in_eof = true;
                self.pipe.cv.notify_all();
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Streaming LZMA2 decoder backed by the official LZMA SDK 26.00 C decoder (`Lzma2Dec`).
pub struct Lzma2Decoder<R: Read> {
    inner: R,
    dec: NonNull<HzLzma2Dec>,
    in_buf: Vec<u8>,
    in_pos: usize,
    in_len: usize,
    eof: bool,
    finished: bool,
}

// Safety: CLzma2Dec has no thread-local state and is exclusively owned by Lzma2Decoder.
unsafe impl<R: Read + Send> Send for Lzma2Decoder<R> {}

impl<R: Read> Lzma2Decoder<R> {
    pub fn new(inner: R, prop: u8) -> io::Result<Self> {
        let mut err = 0i32;
        let ptr = unsafe { hz_lzma2_dec_create(prop, &mut err) };
        let dec = NonNull::new(ptr)
            .ok_or_else(|| io::Error::other(format!("LZMA2 dec init error code {err}")))?;
        Ok(Self {
            inner,
            dec,
            in_buf: vec![0u8; DEC_IN_BUF],
            in_pos: 0,
            in_len: 0,
            eof: false,
            finished: false,
        })
    }
}

impl<R: Read> Read for Lzma2Decoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.finished {
            return Ok(0);
        }
        let mut produced = 0usize;
        while produced < buf.len() {
            if self.in_pos == self.in_len && !self.eof {
                let n = self.inner.read(&mut self.in_buf)?;
                self.in_pos = 0;
                self.in_len = n;
                if n == 0 {
                    self.eof = true;
                }
            }

            let mut dst_len = buf.len() - produced;
            let mut src_len = self.in_len - self.in_pos;
            let mut status = 0i32;
            let src_ptr = unsafe { self.in_buf.as_mut_ptr().add(self.in_pos) };
            let dst_ptr = unsafe { buf.as_mut_ptr().add(produced) };

            let res = unsafe {
                hz_lzma2_dec_decode(
                    self.dec.as_ptr(),
                    dst_ptr,
                    &mut dst_len,
                    src_ptr,
                    &mut src_len,
                    &mut status,
                )
            };
            self.in_pos += src_len;
            produced += dst_len;

            if res != SZ_OK {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("LZMA2 decode error code {res}"),
                ));
            }
            if status == 1 {
                self.finished = true;
                break;
            }
            if dst_len == 0 && src_len == 0 && self.eof {
                break;
            }
        }
        Ok(produced)
    }
}

impl<R: Read> Drop for Lzma2Decoder<R> {
    fn drop(&mut self) {
        unsafe { hz_lzma2_dec_destroy(self.dec.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lzma2_roundtrip_small_and_multimb() {
        let mut data = Vec::with_capacity(4 * 1024 * 1024);
        for i in 0..(1024 * 128) {
            data.extend_from_slice(format!("hyperzip-lzma2-line-{i:08x}\n").as_bytes());
        }

        let mut enc = Lzma2Encoder::new(Vec::new(), 5, 0, 4, 0, None).expect("enc create");
        let prop = enc.properties();
        enc.write_all(&data).expect("enc write");
        let compressed = enc.finish().expect("enc finish");
        assert!(compressed.len() < data.len() / 5);

        let mut dec = Lzma2Decoder::new(compressed.as_slice(), prop).expect("dec create");
        let mut out = Vec::new();
        dec.read_to_end(&mut out).expect("dec read");
        assert_eq!(out, data);
    }
}
