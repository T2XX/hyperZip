//! Throttled streaming progress reporting for huge single files.
//!
//! Per-entry progress callbacks only fire when an entry is fully consumed, so a
//! single 50 GiB file would leave the GUI/CLI progress bar frozen for minutes.
//! [`ProgressReader`] wraps any `Read` and emits `ProgressEvent`s at a bounded
//! rate (default 100 ms) while data flows, giving live percent & speed for the
//! streaming paths: 7z compression, TAR entries, single-stream (`.gz/.zst/.xz/.bz2`)
//! formats, plus an inline helper for the ZIP large-file loop.

use crate::types::{ProgressCallback, ProgressEvent};
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Minimum interval between streaming progress events (throttle window).
pub const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// Emit a throttled mid-file streaming `ProgressEvent`.
///
/// Used by the ZIP large-file loop where the byte counter lives outside the
/// reader. Emits the first event immediately, then at most once per
/// [`PROGRESS_EMIT_INTERVAL`]. The final per-entry event is still emitted by the
/// caller afterwards, so no forcing is needed here.
#[allow(clippy::too_many_arguments)]
pub fn emit_streaming_progress(
    progress: Option<&ProgressCallback>,
    last_emit: &mut Option<Instant>,
    stage: &str,
    current_item: &str,
    processed_entries: usize,
    total_entries: usize,
    processed_bytes: u64,
    total_bytes: u64,
    start: Instant,
) {
    let Some(cb) = progress else { return };
    let now = Instant::now();
    let due = match *last_emit {
        None => true,
        Some(t) => now.duration_since(t) >= PROGRESS_EMIT_INTERVAL,
    };
    if !due {
        return;
    }
    *last_emit = Some(now);
    let elapsed = start.elapsed().as_secs_f64().max(0.001);
    cb(ProgressEvent {
        stage: stage.to_string(),
        current_item: current_item.to_string(),
        processed_entries,
        total_entries,
        processed_bytes,
        total_bytes,
        speed_bytes_per_sec: (processed_bytes as f64) / elapsed,
        percent: if total_bytes > 0 {
            (processed_bytes as f32 / total_bytes as f32 * 100.0).min(100.0)
        } else {
            (processed_entries as f32 / total_entries.max(1) as f32 * 100.0).min(100.0)
        },
        current_volume: 0,
        total_volumes: 0,
    });
}

/// Map an inner operation's 0–100% progress onto the `[base, base + span]` range
/// of a larger composite operation (e.g. extract-then-recompress modify).
pub fn scale_progress(
    progress: Option<&ProgressCallback>,
    stage: &str,
    base: f32,
    span: f32,
) -> Option<ProgressCallback> {
    let cb = progress?.clone();
    let stage = stage.to_string();
    Some(Arc::new(move |mut ev: ProgressEvent| {
        ev.stage = stage.clone();
        ev.percent = base + ev.percent * span / 100.0;
        cb(ev);
    }))
}

/// A `Read` wrapper that emits throttled streaming progress events while the
/// underlying reader is consumed.
///
/// `base_processed_bytes` is the count of input bytes already processed before
/// this file (i.e. all previously written entries); the wrapper adds its own
/// byte count on top when emitting events, so the reported
/// `processed_bytes`/`percent` stay consistent with the per-entry events that
/// the caller emits after each file completes.
pub struct ProgressReader<R: Read> {
    inner: R,
    progress: Option<ProgressCallback>,
    stage: &'static str,
    current_item: String,
    entry_index: usize,
    total_entries: usize,
    base_processed_bytes: u64,
    total_bytes: u64,
    file_processed: u64,
    start: Instant,
    last_emit: Option<Instant>,
}

impl<R: Read> ProgressReader<R> {
    /// Wrap `inner` so consuming it emits throttled `stage` progress events.
    ///
    /// `entry_index` is the 1-based index reported in events (matching the
    /// per-entry events emitted by the caller once the file completes).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        inner: R,
        progress: Option<&ProgressCallback>,
        stage: &'static str,
        current_item: &str,
        entry_index: usize,
        total_entries: usize,
        base_processed_bytes: u64,
        total_bytes: u64,
        start: Instant,
    ) -> Self {
        Self {
            inner,
            progress: progress.cloned(),
            stage,
            current_item: current_item.to_string(),
            entry_index,
            total_entries,
            base_processed_bytes,
            total_bytes,
            file_processed: 0,
            start,
            last_emit: None,
        }
    }

    /// Total bytes this wrapper has observed so far.
    pub fn file_processed(&self) -> u64 {
        self.file_processed
    }

    /// Force-emit the final streaming event (unthrottled) for this file.
    pub fn finish(&mut self) {
        self.emit(true);
    }

    fn emit(&mut self, force: bool) {
        let Some(cb) = &self.progress else { return };
        let now = Instant::now();
        if !force {
            let due = match self.last_emit {
                None => true,
                Some(t) => now.duration_since(t) >= PROGRESS_EMIT_INTERVAL,
            };
            if !due {
                return;
            }
        }
        self.last_emit = Some(now);
        let processed_bytes = self
            .base_processed_bytes
            .saturating_add(self.file_processed);
        let elapsed = self.start.elapsed().as_secs_f64().max(0.001);
        cb(ProgressEvent {
            stage: self.stage.to_string(),
            current_item: self.current_item.clone(),
            processed_entries: self.entry_index,
            total_entries: self.total_entries,
            processed_bytes,
            total_bytes: self.total_bytes,
            speed_bytes_per_sec: (processed_bytes as f64) / elapsed,
            percent: if self.total_bytes > 0 {
                (processed_bytes as f32 / self.total_bytes as f32 * 100.0).min(100.0)
            } else {
                (self.entry_index as f32 / self.total_entries.max(1) as f32 * 100.0).min(100.0)
            },
            current_volume: 0,
            total_volumes: 0,
        });
    }
}

impl<R: Read> Read for ProgressReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.file_processed += n as u64;
            self.emit(false);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};

    fn event_log() -> (ProgressCallback, Arc<Mutex<Vec<ProgressEvent>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let sink = log.clone();
        let cb: ProgressCallback = Arc::new(move |e: ProgressEvent| sink.lock().unwrap().push(e));
        (cb, log)
    }

    #[test]
    fn progress_reader_passes_bytes_through_and_reports_totals() {
        let data = vec![0xABu8; 1024 * 1024];
        let (cb, log) = event_log();
        let mut r = ProgressReader::new(
            Cursor::new(data.clone()),
            Some(&cb),
            "compress-stream",
            "big.bin",
            1,
            1,
            0,
            data.len() as u64,
            Instant::now(),
        );
        let mut got = Vec::new();
        let mut buf = vec![0u8; 8192];
        loop {
            let n = r.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        assert_eq!(got, data);
        assert_eq!(r.file_processed(), data.len() as u64);
        // At least one streaming event fired during the read, and all events
        // report the correct byte accounting.
        let events = log.lock().unwrap();
        assert!(!events.is_empty());
        for e in events.iter() {
            assert_eq!(e.stage, "compress-stream");
            assert_eq!(e.total_bytes, data.len() as u64);
            assert!(e.processed_bytes <= data.len() as u64);
        }
    }

    #[test]
    fn progress_reader_without_callback_is_transparent() {
        let data = vec![1u8; 4096];
        let mut r = ProgressReader::new(
            Cursor::new(data.clone()),
            None,
            "compress",
            "x",
            1,
            1,
            0,
            0,
            Instant::now(),
        );
        let mut got = Vec::new();
        r.read_to_end(&mut got).unwrap();
        assert_eq!(got, data);
    }

    #[test]
    fn progress_reader_respects_base_offset() {
        let (cb, log) = event_log();
        let mut r = ProgressReader::new(
            Cursor::new(vec![0u8; 4096]),
            Some(&cb),
            "compress",
            "second.bin",
            2,
            3,
            10_000, // bytes already processed by earlier entries
            20_000,
            Instant::now(),
        );
        std::io::copy(&mut r, &mut std::io::sink()).unwrap();
        let events = log.lock().unwrap();
        let last = events.last().unwrap();
        assert!(last.processed_bytes >= 10_000 && last.processed_bytes <= 14_096);
    }

    #[test]
    fn progress_reader_throttles_event_rate() {
        let (cb, log) = event_log();
        let mut r = ProgressReader::new(
            Cursor::new(vec![0u8; 65536]),
            Some(&cb),
            "compress-stream",
            "throttled.bin",
            1,
            1,
            0,
            65536,
            Instant::now(),
        );
        // Many tiny reads: without throttling each would emit an event.
        let mut buf = [0u8; 1];
        let mut reads = 0;
        while r.read(&mut buf).unwrap() > 0 {
            reads += 1;
        }
        r.finish();
        let events = log.lock().unwrap().len();
        assert_eq!(reads, 65536);
        // Throttled to ~1 per 100 ms + the forced final emit; fast tests finish
        // well under a second, so the event count must be tiny.
        assert!(
            events <= 16,
            "throttle violated: {events} events for {reads} reads"
        );
    }
}
