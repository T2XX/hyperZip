use crate::cli::args::CliPreset;
use crate::util::format_bytes;
use anyhow::{bail, ensure, Context, Result};
use hyperzip_core::types::{
    ArchiveFormat, CancelToken, CompressOptions, CompressionPreset, ExtractOptions,
};
use hyperzip_core::{hash, HyperEngine};
use hyperzip_win::cpu::CoreMode;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Instant;

const DEFAULT_FORMATS: [&str; 4] = ["zip", "7z", "tar.zst", "tar.gz"];
const MIB: f64 = 1024.0 * 1024.0;

pub(crate) struct BenchOptions {
    pub(crate) small_files: usize,
    pub(crate) formats: Option<Vec<String>>,
    pub(crate) presets: Option<Vec<CliPreset>>,
    pub(crate) levels: Option<Vec<i32>>,
    pub(crate) input: Option<PathBuf>,
    pub(crate) rounds: usize,
    pub(crate) skip_extract: bool,
    pub(crate) report_paths: Vec<PathBuf>,
    pub(crate) threads: Option<usize>,
    pub(crate) core_mode: CoreMode,
    pub(crate) json_mode: bool,
}

#[derive(Clone, Serialize)]
pub(crate) struct ComparisonRow {
    pub(crate) format: String,
    pub(crate) codec: String,
    pub(crate) preset: String,
    pub(crate) level: Option<i32>,
    pub(crate) archive_bytes: u64,
    pub(crate) total_input_bytes: u64,
    pub(crate) ratio_percent: f64,
    pub(crate) savings_percent: f64,
    pub(crate) compress_ms: f64,
    pub(crate) compress_mb_s: f64,
    pub(crate) extract_ms: Option<f64>,
    pub(crate) extract_mb_s: Option<f64>,
}

impl ComparisonRow {
    fn level_label(&self) -> String {
        match self.level {
            Some(lv) => format!("L{lv}"),
            None => self.preset.clone(),
        }
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct ComparisonReport {
    pub(crate) generated_at: String,
    pub(crate) input: String,
    pub(crate) threads: Option<usize>,
    pub(crate) core_mode: String,
    pub(crate) rounds: usize,
    pub(crate) total_input_bytes: u64,
    pub(crate) rows: Vec<ComparisonRow>,
}

#[derive(Serialize)]
struct BaselineJson {
    small_files: usize,
    total_bytes: u64,
    #[serde(skip)]
    zip_archive_bytes: u64,
    zip_compress_ms: u64,
    zip_parallel_extract_ms: u64,
    zip_single_thread_extract_ms: u64,
    parallel_speedup_x: f64,
    tar_zst_stream_ms: u64,
    tar_zst_bytes: u64,
    blake3_32mb_mb_per_sec: f64,
    extracted_files: usize,
}

#[derive(Serialize)]
struct BenchJsonOutput {
    #[serde(flatten)]
    baseline: BaselineJson,
    comparison: ComparisonReport,
    reports: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReportFormat {
    Markdown,
    Csv,
    Html,
    Json,
}

#[derive(Clone)]
struct BenchCase {
    format: ArchiveFormat,
    preset: CompressionPreset,
    preset_label: String,
    level: Option<i32>,
}

pub(crate) fn run_builtin_benchmark(opts: BenchOptions) -> Result<()> {
    ensure!(opts.small_files > 0, "--small-files must be at least 1");
    ensure!(opts.rounds > 0, "--rounds must be at least 1");
    if let Some(input) = &opts.input {
        ensure!(
            input.exists(),
            "Custom benchmark input does not exist: {}",
            input.display()
        );
    }

    let report_formats: Vec<(PathBuf, ReportFormat)> = opts
        .report_paths
        .iter()
        .map(|p| report_format_for_path(p).map(|f| (p.clone(), f)))
        .collect::<Result<_>>()?;

    let formats = parse_formats(opts.formats.as_deref())?;
    let is_single_file_input = opts.input.as_ref().is_some_and(|p| p.is_file());
    for fmt in &formats {
        if is_single_stream_format(*fmt) && !is_single_file_input {
            bail!(
                "Single-stream format '.{}' only compresses one file and cannot represent a multi-file corpus; use '.tar.{}' or pass a single file via --input",
                fmt.default_extension(),
                fmt.default_extension()
            );
        }
    }

    let cases = build_cases(&formats, opts.presets.as_deref(), opts.levels.as_deref());
    let input_sources = match &opts.input {
        Some(path) => vec![path.clone()],
        None => Vec::new(),
    };

    let tmp = tempfile::tempdir()?;
    let input_sources = if opts.input.is_some() {
        input_sources
    } else {
        let src_dir = tmp.path().join("small_set");
        std::fs::create_dir_all(&src_dir)?;
        write_synthetic_corpus(&src_dir, opts.small_files)?;
        vec![src_dir]
    };

    let input_description = match &opts.input {
        Some(p) => p.display().to_string(),
        None => format!("{} synthetic 4 KiB files", opts.small_files),
    };
    let total_input_bytes = input_sources
        .iter()
        .map(|p| directory_or_file_size(p))
        .sum::<u64>();

    let comparison = run_comparison_matrix(
        &cases,
        &input_sources,
        total_input_bytes,
        &input_description,
        tmp.path(),
        &opts,
    )?;

    let baseline = run_engine_baseline(
        &input_sources,
        opts.small_files,
        opts.threads,
        opts.core_mode,
        tmp.path(),
        &CancelToken::new(),
    )?;

    let mut written_reports = Vec::new();
    for (path, kind) in &report_formats {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let content = render_report(&comparison, *kind)?;
        std::fs::write(path, content)
            .with_context(|| format!("Failed to write benchmark report {}", path.display()))?;
        written_reports.push(path.display().to_string());
    }

    if opts.json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&BenchJsonOutput {
                baseline,
                comparison,
                reports: written_reports,
            })?
        );
    } else {
        print_human_comparison(&comparison, &written_reports);
        print_human_baseline(&baseline, opts.input.is_none());
    }

    Ok(())
}

fn parse_formats(raw: Option<&[String]>) -> Result<Vec<ArchiveFormat>> {
    let mut formats = Vec::new();
    if let Some(list) = raw {
        ensure!(!list.is_empty(), "--formats cannot be empty");
        for item in list {
            let fmt = parse_bench_format(item)?;
            if !formats.contains(&fmt) {
                formats.push(fmt);
            }
        }
    } else {
        for item in DEFAULT_FORMATS {
            formats.push(parse_bench_format(item)?);
        }
    }
    Ok(formats)
}

fn parse_bench_format(raw: &str) -> Result<ArchiveFormat> {
    let s = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    let fmt = match s.as_str() {
        "zip" => ArchiveFormat::Zip,
        "7z" => ArchiveFormat::SevenZ,
        "tar" => ArchiveFormat::Tar,
        "tar.gz" | "tgz" => ArchiveFormat::TarGz,
        "tar.zst" | "tar.zstd" | "tzst" => ArchiveFormat::TarZst,
        "tar.xz" | "txz" => ArchiveFormat::TarXz,
        "tar.bz2" | "tbz2" | "tbz" => ArchiveFormat::TarBz2,
        "tar.br" | "tbr" => ArchiveFormat::TarBr,
        "tar.lz4" | "tlz4" => ArchiveFormat::TarLz4,
        "gz" | "gzip" => ArchiveFormat::Gz,
        "zst" | "zstd" => ArchiveFormat::Zst,
        "xz" => ArchiveFormat::Xz,
        "bz2" | "bzip2" => ArchiveFormat::Bz2,
        "br" | "brotli" => ArchiveFormat::Br,
        "lz4" => ArchiveFormat::Lz4,
        _ => {
            let probe_name = format!("bench.{s}");
            match ArchiveFormat::from_path_extension(Path::new(&probe_name)) {
                Some(f) if !f.is_writable() => {
                    bail!("Format '{raw}' is read-only and cannot be benchmarked for compression")
                }
                _ => bail!(
                    "Unknown benchmark format '{raw}'. Examples: zip, 7z, tar, tar.gz, tar.zst, tar.xz, tar.bz2, tar.br, tar.lz4"
                ),
            };
        }
    };
    Ok(fmt)
}

fn is_single_stream_format(fmt: ArchiveFormat) -> bool {
    matches!(
        fmt,
        ArchiveFormat::Gz
            | ArchiveFormat::Zst
            | ArchiveFormat::Xz
            | ArchiveFormat::Bz2
            | ArchiveFormat::Br
            | ArchiveFormat::Lz4
    )
}

fn preset_from_cli(p: CliPreset) -> CompressionPreset {
    match p {
        CliPreset::Fast => CompressionPreset::Fast,
        CliPreset::Balanced => CompressionPreset::Balanced,
        CliPreset::Ultra => CompressionPreset::Ultra,
        CliPreset::Custom => CompressionPreset::Custom,
    }
}

fn preset_name(p: CompressionPreset) -> String {
    match p {
        CompressionPreset::Fast => "fast",
        CompressionPreset::Balanced => "balanced",
        CompressionPreset::Ultra => "ultra",
        CompressionPreset::Custom => "custom",
    }
    .to_string()
}

fn build_cases(
    formats: &[ArchiveFormat],
    presets: Option<&[CliPreset]>,
    levels: Option<&[i32]>,
) -> Vec<BenchCase> {
    let mut cases = Vec::new();
    for &format in formats {
        if let Some(levels) = levels {
            for &raw_level in levels {
                let level = clamp_level_for_format(format, CompressionPreset::Balanced, raw_level);
                cases.push(BenchCase {
                    format,
                    preset: CompressionPreset::Balanced,
                    preset_label: "custom".to_string(),
                    level: Some(level),
                });
            }
        } else {
            let presets = match presets {
                Some(list) if !list.is_empty() => list.to_vec(),
                _ => vec![CliPreset::Fast, CliPreset::Balanced, CliPreset::Ultra],
            };
            for p in presets {
                let preset = preset_from_cli(p);
                cases.push(BenchCase {
                    format,
                    preset,
                    preset_label: preset_name(preset),
                    level: None,
                });
            }
        }
    }
    cases
}

fn codec_for_case(format: ArchiveFormat, preset: CompressionPreset) -> &'static str {
    match format {
        ArchiveFormat::Zip => match preset {
            CompressionPreset::Fast | CompressionPreset::Ultra => "zstd",
            _ => "deflate",
        },
        ArchiveFormat::SevenZ => match preset {
            CompressionPreset::Fast => "zstd",
            _ => "lzma2",
        },
        ArchiveFormat::Tar => "store",
        ArchiveFormat::TarGz => "gzip",
        ArchiveFormat::TarZst => "zstd",
        ArchiveFormat::TarXz => "xz",
        ArchiveFormat::TarBz2 => "bzip2",
        ArchiveFormat::TarBr => "brotli",
        ArchiveFormat::TarLz4 => "lz4",
        _ => "stream",
    }
}

fn clamp_level_for_format(format: ArchiveFormat, preset: CompressionPreset, level: i32) -> i32 {
    match format {
        ArchiveFormat::Zip => {
            if codec_for_case(format, preset) == "zstd" {
                level.clamp(1, 22)
            } else {
                level.clamp(0, 9)
            }
        }
        ArchiveFormat::SevenZ | ArchiveFormat::TarGz | ArchiveFormat::TarXz => level.clamp(0, 9),
        ArchiveFormat::TarZst => level.clamp(1, 22),
        ArchiveFormat::TarBz2 => level.clamp(1, 9),
        ArchiveFormat::TarBr => level.clamp(0, 11),
        _ => level.clamp(0, 22),
    }
}

fn run_comparison_matrix(
    cases: &[BenchCase],
    inputs: &[PathBuf],
    total_input_bytes: u64,
    input_description: &str,
    work_dir: &Path,
    opts: &BenchOptions,
) -> Result<ComparisonReport> {
    let cancel = CancelToken::new();
    let mut rows = Vec::with_capacity(cases.len());
    let total_cases = cases.len();

    for (idx, case) in cases.iter().enumerate() {
        if !opts.json_mode {
            eprintln!(
                "[{}/{}] Benchmarking .{} ({})...",
                idx + 1,
                total_cases,
                case.format.default_extension(),
                case.level
                    .map(|l| format!("L{l}"))
                    .unwrap_or_else(|| case.preset_label.clone())
            );
        }
        let mut compress_ms_sum = 0.0;
        let mut extract_ms_sum = 0.0;
        let mut archive_bytes = 0u64;

        for round in 0..opts.rounds {
            let archive_path = work_dir.join(format!(
                "case_{idx}_r{round}.{}",
                case.format.default_extension()
            ));
            let comp_opts = CompressOptions {
                format: Some(case.format),
                preset: case.preset,
                level: case.level,
                threads: opts.threads,
                core_mode: opts.core_mode,
                ..Default::default()
            };

            let t0 = Instant::now();
            let rep = HyperEngine::compress(&archive_path, inputs, &comp_opts, &cancel, None)
                .with_context(|| {
                    format!(
                        "Benchmark compression failed for .{} ({})",
                        case.format.default_extension(),
                        case.preset_label
                    )
                })?;
            compress_ms_sum += t0.elapsed().as_secs_f64() * 1000.0;
            archive_bytes = rep.archive_bytes;

            if !opts.skip_extract {
                let out_dir = work_dir.join(format!("case_{idx}_out_{round}"));
                let t1 = Instant::now();
                HyperEngine::extract(
                    &archive_path,
                    &out_dir,
                    &ExtractOptions {
                        threads: opts.threads,
                        core_mode: opts.core_mode,
                        use_password_vault: false,
                        ..Default::default()
                    },
                    &cancel,
                    None,
                )
                .with_context(|| {
                    format!(
                        "Benchmark extraction failed for .{} ({})",
                        case.format.default_extension(),
                        case.preset_label
                    )
                })?;
                extract_ms_sum += t1.elapsed().as_secs_f64() * 1000.0;
                let _ = std::fs::remove_dir_all(&out_dir);
            }

            let _ = std::fs::remove_file(&archive_path);
        }

        let n = opts.rounds as f64;
        let compress_ms = (compress_ms_sum / n).max(0.001);
        let ratio_percent = if total_input_bytes > 0 {
            (archive_bytes as f64 / total_input_bytes as f64) * 100.0
        } else {
            0.0
        };
        let compress_mb_s = throughput_mb_s(total_input_bytes, compress_ms);
        let extract_ms = if opts.skip_extract {
            None
        } else {
            Some((extract_ms_sum / n).max(0.001))
        };

        rows.push(ComparisonRow {
            format: case.format.default_extension().to_string(),
            codec: codec_for_case(case.format, case.preset).to_string(),
            preset: case.preset_label.clone(),
            level: case.level,
            archive_bytes,
            total_input_bytes,
            ratio_percent,
            savings_percent: 100.0 - ratio_percent,
            compress_ms,
            compress_mb_s,
            extract_ms,
            extract_mb_s: extract_ms.map(|ms| throughput_mb_s(total_input_bytes, ms)),
        });
    }

    Ok(ComparisonReport {
        generated_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        input: input_description.to_string(),
        threads: opts.threads,
        core_mode: format!("{:?}", opts.core_mode),
        rounds: opts.rounds,
        total_input_bytes,
        rows,
    })
}

fn run_engine_baseline(
    inputs: &[PathBuf],
    small_files: usize,
    threads: Option<usize>,
    core_mode: CoreMode,
    tmp: &Path,
    cancel: &CancelToken,
) -> Result<BaselineJson> {
    let zip_path = tmp.join("baseline_bench.zip");
    let t0 = Instant::now();
    let comp_rep = HyperEngine::compress(
        &zip_path,
        inputs,
        &CompressOptions {
            preset: CompressionPreset::Fast,
            threads,
            core_mode,
            ..Default::default()
        },
        cancel,
        None,
    )?;
    let zip_compress_ms = t0.elapsed().as_millis() as u64;

    let out_par = tmp.join("out_par");
    let t1 = Instant::now();
    let par_rep = HyperEngine::extract(
        &zip_path,
        &out_par,
        &ExtractOptions {
            threads,
            core_mode,
            use_password_vault: false,
            ..Default::default()
        },
        cancel,
        None,
    )?;
    let par_ms = t1.elapsed().as_millis().max(1) as u64;

    let out_st = tmp.join("out_st");
    let t2 = Instant::now();
    HyperEngine::extract(
        &zip_path,
        &out_st,
        &ExtractOptions {
            threads: Some(1),
            core_mode: CoreMode::All,
            use_password_vault: false,
            ..Default::default()
        },
        cancel,
        None,
    )?;
    let st_ms = t2.elapsed().as_millis().max(1) as u64;

    let tar_zst_path = tmp.join("baseline_bench.tar.zst");
    let t3 = Instant::now();
    let tz_rep = HyperEngine::compress(
        &tar_zst_path,
        inputs,
        &CompressOptions {
            preset: CompressionPreset::Fast,
            threads,
            core_mode,
            ..Default::default()
        },
        cancel,
        None,
    )?;
    let tz_ms = t3.elapsed().as_millis().max(1) as u64;

    let big_buf = vec![0xA5u8; 32 * 1024 * 1024];
    let t4 = Instant::now();
    let _hashes = hash::compute_bytes_hashes(&big_buf);
    let b3_secs = t4.elapsed().as_secs_f64().max(0.0001);
    let b3_mb_s = 32.0 / b3_secs;

    Ok(BaselineJson {
        small_files,
        total_bytes: comp_rep.total_input_bytes,
        zip_archive_bytes: comp_rep.archive_bytes,
        zip_compress_ms,
        zip_parallel_extract_ms: par_ms,
        zip_single_thread_extract_ms: st_ms,
        parallel_speedup_x: st_ms as f64 / par_ms as f64,
        tar_zst_stream_ms: tz_ms,
        tar_zst_bytes: tz_rep.archive_bytes,
        blake3_32mb_mb_per_sec: b3_mb_s,
        extracted_files: par_rep.extracted_files,
    })
}

fn next_u64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545F4914F6CDD1D)
}

fn write_synthetic_corpus(dir: &Path, small_files: usize) -> Result<()> {
    const TOKENS: [&str; 24] = [
        "hyperzip",
        "engine",
        "parallel",
        "compression",
        "zstd",
        "lzma2",
        "deflate",
        "buffer",
        "stream",
        "archive",
        "checksum",
        "crc32",
        "blake3",
        "worker",
        "thread",
        "block",
        "bytes",
        "offset",
        "header",
        "window",
        "encode",
        "decode",
        "0x7f",
        "path=",
    ];
    for i in 0..small_files {
        let mut state = 0x9E3779B97F4A7C15u64 ^ (i as u64).wrapping_mul(0xBF58476D1CE4E5B9);
        let mut buf = Vec::with_capacity(4096);
        while buf.len() < 3072 {
            let r = next_u64(&mut state);
            let token = TOKENS[(r as usize) % TOKENS.len()];
            buf.extend_from_slice(token.as_bytes());
            if (r >> 8).is_multiple_of(11) {
                buf.extend_from_slice(format!("{} ", (r >> 16) % 1000).as_bytes());
            }
            buf.push(if (r >> 12).is_multiple_of(7) {
                b'\n'
            } else {
                b' '
            });
        }
        buf.truncate(3072);
        for _ in 0..1024 {
            buf.push((next_u64(&mut state) >> 32) as u8);
        }
        std::fs::write(dir.join(format!("file_{i:06}.txt")), &buf)?;
    }
    Ok(())
}

fn directory_or_file_size(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    walkdir_size(path)
}

fn walkdir_size(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += walkdir_size(&p);
            } else if let Ok(m) = entry.metadata() {
                total += m.len();
            }
        }
    }
    total
}

fn throughput_mb_s(bytes: u64, ms: f64) -> f64 {
    (bytes as f64 / MIB) / (ms / 1000.0).max(1e-6)
}

fn print_human_comparison(report: &ComparisonReport, written_reports: &[String]) {
    println!("HyperZip Format & Level Benchmark");
    println!(
        "  Input: {} ({}) | Threads: {} | Core mode: {} | Rounds: {}",
        report.input,
        format_bytes(report.total_input_bytes),
        report
            .threads
            .map(|t| t.to_string())
            .unwrap_or_else(|| "auto".to_string()),
        report.core_mode,
        report.rounds
    );
    println!();

    let headers = [
        "Format",
        "Codec",
        "Level/Preset",
        "Size",
        "Ratio",
        "Saved",
        "Comp ms",
        "Comp MB/s",
        "Ext ms",
        "Ext MB/s",
    ];
    let rows: Vec<Vec<String>> = report
        .rows
        .iter()
        .map(|r| {
            vec![
                r.format.clone(),
                r.codec.clone(),
                r.level_label(),
                format_bytes(r.archive_bytes),
                format!("{:.2}%", r.ratio_percent),
                format!("{:.2}%", r.savings_percent),
                format!("{:.1}", r.compress_ms),
                format!("{:.1}", r.compress_mb_s),
                r.extract_ms
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "-".into()),
                r.extract_mb_s
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "-".into()),
            ]
        })
        .collect();
    print!("{}", render_text_table(&headers, &rows));

    if !report.rows.is_empty() {
        if let Some(best) = report
            .rows
            .iter()
            .min_by(|a, b| a.ratio_percent.total_cmp(&b.ratio_percent))
        {
            println!(
                "  Best ratio:        .{} ({}) -> {:.2}% of input, saves {} ({:.2}%)",
                best.format,
                best.level_label(),
                best.ratio_percent,
                format_bytes(report.total_input_bytes.saturating_sub(best.archive_bytes)),
                best.savings_percent
            );
        }
        if let Some(fastest) = report
            .rows
            .iter()
            .min_by(|a, b| a.compress_ms.total_cmp(&b.compress_ms))
        {
            println!(
                "  Fastest compress:  .{} ({}) -> {:.1} MB/s ({:.1} ms)",
                fastest.format,
                fastest.level_label(),
                fastest.compress_mb_s,
                fastest.compress_ms
            );
        }
        if let Some(fastest) = report
            .rows
            .iter()
            .filter(|r| r.extract_ms.is_some())
            .min_by(|a, b| {
                a.extract_ms
                    .unwrap_or(f64::MAX)
                    .total_cmp(&b.extract_ms.unwrap_or(f64::MAX))
            })
        {
            println!(
                "  Fastest extract:   .{} ({}) -> {:.1} MB/s ({:.1} ms)",
                fastest.format,
                fastest.level_label(),
                fastest.extract_mb_s.unwrap_or(0.0),
                fastest.extract_ms.unwrap_or(0.0)
            );
        }
    }

    if !written_reports.is_empty() {
        println!("  Reports written:   {}", written_reports.join(", "));
    }
    println!();
}

fn print_human_baseline(b: &BaselineJson, synthetic: bool) {
    if synthetic {
        println!(
            "HyperZip Engine Baseline ({} x 4KB files, {}):",
            b.small_files,
            format_bytes(b.total_bytes)
        );
    } else {
        println!(
            "HyperZip Engine Baseline (custom input, {}):",
            format_bytes(b.total_bytes)
        );
    }
    println!(
        "  ZIP Compress (Fast/Zstd):      {} ms -> {}",
        b.zip_compress_ms,
        format_bytes(b.zip_archive_bytes)
    );
    println!(
        "  ZIP Parallel Extract (mmap):   {} ms",
        b.zip_parallel_extract_ms
    );
    println!(
        "  ZIP Single-Thread Extract:     {} ms",
        b.zip_single_thread_extract_ms
    );
    println!(
        "  Parallel Speedup:              {:.2}x",
        b.parallel_speedup_x
    );
    println!(
        "  TAR.ZST Streaming (zero-temp): {} ms -> {}",
        b.tar_zst_stream_ms,
        format_bytes(b.tar_zst_bytes)
    );
    println!(
        "  BLAKE3+SHA256+CRC32 (32 MB):   {:.1} MB/s",
        b.blake3_32mb_mb_per_sec
    );
}

fn render_text_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(cell.chars().count());
            }
        }
    }
    let separator: String = format!(
        "+{}+",
        widths
            .iter()
            .map(|w| "-".repeat(w + 2))
            .collect::<Vec<_>>()
            .join("+")
    );
    let mut out = String::new();
    out.push_str(&separator);
    out.push('\n');
    let render_row = |cells: &[String]| -> String {
        let formatted: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| format!(" {:<width$} ", c, width = widths[i]))
            .collect();
        format!("|{}|\n", formatted.join("|"))
    };
    let header_cells: Vec<String> = headers.iter().map(|s| s.to_string()).collect();
    out.push_str(&render_row(&header_cells));
    out.push_str(&separator);
    out.push('\n');
    for row in rows {
        out.push_str(&render_row(row));
    }
    out.push_str(&separator);
    out.push('\n');
    out
}

fn report_format_for_path(path: &Path) -> Result<ReportFormat> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "markdown" => Ok(ReportFormat::Markdown),
        "csv" => Ok(ReportFormat::Csv),
        "html" | "htm" => Ok(ReportFormat::Html),
        "json" => Ok(ReportFormat::Json),
        _ => bail!(
            "Unsupported report extension for '{}'. Supported: .md, .csv, .html, .json",
            path.display()
        ),
    }
}

fn render_report(report: &ComparisonReport, kind: ReportFormat) -> Result<String> {
    match kind {
        ReportFormat::Markdown => Ok(render_markdown_report(report)),
        ReportFormat::Csv => Ok(render_csv_report(report)),
        ReportFormat::Html => Ok(render_html_report(report)),
        ReportFormat::Json => Ok(serde_json::to_string_pretty(report)?),
    }
}

fn extract_cell(row: &ComparisonRow) -> String {
    row.extract_ms
        .map(|v| format!("{v:.2}"))
        .unwrap_or_default()
}

fn render_markdown_report(report: &ComparisonReport) -> String {
    let mut out = String::new();
    out.push_str("# HyperZip Format & Compression Level Benchmark Report\n\n");
    out.push_str(&format!("- Generated: {}\n", report.generated_at));
    out.push_str(&format!("- Input: {}\n", report.input));
    out.push_str(&format!(
        "- Input size: {} ({} bytes)\n",
        format_bytes(report.total_input_bytes),
        report.total_input_bytes
    ));
    out.push_str(&format!(
        "- Threads: {} | Core mode: {} | Rounds (average): {}\n\n",
        report
            .threads
            .map(|t| t.to_string())
            .unwrap_or_else(|| "auto".into()),
        report.core_mode,
        report.rounds
    ));
    out.push_str("Lower `Ratio` is smaller output; higher `MB/s` is faster. Explicit levels (`--levels`) are clamped per codec.\n\n");
    out.push_str("| Format | Codec | Level / Preset | Archive Size | Ratio | Savings | Compress (ms) | Compress (MB/s) | Extract (ms) | Extract (MB/s) |\n");
    out.push_str("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for r in &report.rows {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {:.2}% | {:.2}% | {:.2} | {:.2} | {} | {} |\n",
            r.format,
            r.codec,
            r.level_label(),
            format_bytes(r.archive_bytes),
            r.ratio_percent,
            r.savings_percent,
            r.compress_ms,
            r.compress_mb_s,
            r.extract_ms
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "-".into()),
            r.extract_mb_s
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "-".into()),
        ));
    }
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn render_csv_report(report: &ComparisonReport) -> String {
    let mut out = String::from(
        "format,codec,preset,level,archive_bytes,total_input_bytes,ratio_percent,savings_percent,compress_ms,compress_mb_s,extract_ms,extract_mb_s\n",
    );
    for r in &report.rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{:.4},{:.4},{:.3},{:.3},{},{}\n",
            csv_escape(&r.format),
            csv_escape(&r.codec),
            csv_escape(&r.preset),
            r.level.map(|l| l.to_string()).unwrap_or_default(),
            r.archive_bytes,
            r.total_input_bytes,
            r.ratio_percent,
            r.savings_percent,
            r.compress_ms,
            r.compress_mb_s,
            extract_cell(r),
            r.extract_mb_s
                .map(|v| format!("{v:.3}"))
                .unwrap_or_default(),
        ));
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_html_report(report: &ComparisonReport) -> String {
    let best_ratio = report
        .rows
        .iter()
        .min_by(|a, b| a.ratio_percent.total_cmp(&b.ratio_percent));
    let fastest_comp = report
        .rows
        .iter()
        .min_by(|a, b| a.compress_ms.total_cmp(&b.compress_ms));

    let mut cards = format!(
        "<div class=\"card\"><div class=\"label\">Input size</div><div class=\"value\">{}</div></div>\
         <div class=\"card\"><div class=\"label\">Combinations</div><div class=\"value\">{}</div></div>",
        format_bytes(report.total_input_bytes),
        report.rows.len()
    );
    if let Some(b) = best_ratio {
        cards.push_str(&format!(
            "<div class=\"card accent\"><div class=\"label\">Best compression ratio</div><div class=\"value\">.{} ({})</div><div class=\"sub\">{:.2}% of original</div></div>",
            html_escape(&b.format),
            html_escape(&b.level_label()),
            b.ratio_percent
        ));
    }
    if let Some(f) = fastest_comp {
        cards.push_str(&format!(
            "<div class=\"card accent\"><div class=\"label\">Fastest compression</div><div class=\"value\">.{} ({})</div><div class=\"sub\">{:.1} MB/s</div></div>",
            html_escape(&f.format),
            html_escape(&f.level_label()),
            f.compress_mb_s
        ));
    }

    let mut rows_html = String::new();
    for r in &report.rows {
        let ratio_bar = r.ratio_percent.clamp(0.0, 100.0);
        rows_html.push_str(&format!(
            "<tr><td><strong>.{}</strong></td><td>{}</td><td>{}</td><td class=\"num\">{}</td>\
             <td class=\"num\"><div class=\"bar-wrap\"><div class=\"bar\" style=\"width:{ratio_bar:.1}%\"></div><span>{:.2}%</span></div></td>\
             <td class=\"num\">{:.2}%</td><td class=\"num\">{:.2}</td><td class=\"num\">{:.2}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
            html_escape(&r.format),
            html_escape(&r.codec),
            html_escape(&r.level_label()),
            format_bytes(r.archive_bytes),
            r.ratio_percent,
            r.savings_percent,
            r.compress_ms,
            r.compress_mb_s,
            r.extract_ms.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
            r.extract_mb_s.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>HyperZip Format Benchmark Report</title>
<style>
:root {{ color-scheme: light; --bg: #f6f8fb; --card: #fff; --text: #1b2330; --muted: #64748b; --accent: #2563eb; --border: #e2e8f0; }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; padding: 32px 20px; background: var(--bg); color: var(--text); font-family: -apple-system, "Segoe UI", Roboto, sans-serif; line-height: 1.5; }}
main {{ max-width: 1200px; margin: 0 auto; }}
h1 {{ margin: 0 0 6px; font-size: 26px; }}
.meta {{ color: var(--muted); font-size: 14px; margin-bottom: 20px; }}
.cards {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(210px, 1fr)); gap: 14px; margin-bottom: 24px; }}
.card {{ background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 16px 18px; box-shadow: 0 1px 3px rgba(15,23,42,.05); }}
.card.accent {{ border-color: #bfdbfe; }}
.label {{ font-size: 12px; text-transform: uppercase; letter-spacing: .04em; color: var(--muted); }}
.value {{ font-size: 20px; font-weight: 650; margin-top: 4px; }}
.sub {{ font-size: 13px; color: var(--muted); margin-top: 2px; }}
.panel {{ background: var(--card); border: 1px solid var(--border); border-radius: 12px; overflow-x: auto; box-shadow: 0 1px 3px rgba(15,23,42,.05); }}
table {{ width: 100%; border-collapse: collapse; font-size: 13.5px; white-space: nowrap; }}
th, td {{ padding: 11px 14px; border-bottom: 1px solid var(--border); text-align: left; }}
th {{ background: #f8fafc; font-weight: 600; color: #334155; position: sticky; top: 0; }}
tr:last-child td {{ border-bottom: none; }}
tr:hover td {{ background: #f8fbff; }}
.num {{ text-align: right; font-variant-numeric: tabular-nums; }}
.bar-wrap {{ position: relative; min-width: 110px; height: 20px; background: #eef2ff; border-radius: 5px; overflow: hidden; }}
.bar {{ position: absolute; left: 0; top: 0; bottom: 0; background: rgba(37,99,235,.22); }}
.bar-wrap span {{ position: relative; display: block; text-align: right; padding-right: 6px; line-height: 20px; font-size: 12px; }}
.note {{ color: var(--muted); font-size: 13px; margin-top: 14px; }}
</style>
</head>
<body>
<main>
<h1>HyperZip Format &amp; Compression Level Benchmark</h1>
<div class="meta">Generated {generated} &middot; Input: {input} &middot; Threads: {threads} &middot; Core mode: {core_mode} &middot; Rounds: {rounds}</div>
<div class="cards">{cards}</div>
<div class="panel"><table>
<thead><tr><th>Format</th><th>Codec</th><th>Level / Preset</th><th class="num">Archive Size</th><th class="num">Ratio</th><th class="num">Savings</th><th class="num">Compress (ms)</th><th class="num">Compress (MB/s)</th><th class="num">Extract (ms)</th><th class="num">Extract (MB/s)</th></tr></thead>
<tbody>{rows}</tbody>
</table></div>
<p class="note">Lower ratio is smaller output; higher MB/s is faster. Explicit levels (--levels) are clamped to each codec's supported range. Speed figures are the average across rounds.</p>
</main>
</body>
</html>
"#,
        generated = html_escape(&report.generated_at),
        input = html_escape(&report.input),
        threads = report
            .threads
            .map(|t| t.to_string())
            .unwrap_or_else(|| "auto".into()),
        core_mode = html_escape(&report.core_mode),
        rounds = report.rounds,
        cards = cards,
        rows = rows_html,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compound_aliases_and_rejects_readonly_formats() {
        assert_eq!(
            parse_bench_format(".tar.zstd").unwrap(),
            ArchiveFormat::TarZst
        );
        assert_eq!(parse_bench_format("tgz").unwrap(), ArchiveFormat::TarGz);
        assert_eq!(parse_bench_format("7Z").unwrap(), ArchiveFormat::SevenZ);
        assert!(parse_bench_format("rar").is_err());
        assert!(parse_bench_format("not-a-format").is_err());
    }

    #[test]
    fn clamps_explicit_levels_to_codec_ranges() {
        assert_eq!(
            clamp_level_for_format(ArchiveFormat::Zip, CompressionPreset::Balanced, 22),
            9
        );
        assert_eq!(
            clamp_level_for_format(ArchiveFormat::TarZst, CompressionPreset::Balanced, 0),
            1
        );
        assert_eq!(
            clamp_level_for_format(ArchiveFormat::TarBr, CompressionPreset::Balanced, 19),
            11
        );
    }

    #[test]
    fn report_formats_and_renderers_work() {
        assert_eq!(
            report_format_for_path(Path::new("out/report.md")).unwrap(),
            ReportFormat::Markdown
        );
        assert_eq!(
            report_format_for_path(Path::new("report.JSON")).unwrap(),
            ReportFormat::Json
        );
        assert!(report_format_for_path(Path::new("report.txt")).is_err());

        let report = ComparisonReport {
            generated_at: "2026-12-25 12:00:00".into(),
            input: "test <input>".into(),
            threads: Some(4),
            core_mode: "All".into(),
            rounds: 1,
            total_input_bytes: 4096,
            rows: vec![ComparisonRow {
                format: "zip".into(),
                codec: "deflate".into(),
                preset: "fast".into(),
                level: None,
                archive_bytes: 2048,
                total_input_bytes: 4096,
                ratio_percent: 50.0,
                savings_percent: 50.0,
                compress_ms: 10.0,
                compress_mb_s: 400.0,
                extract_ms: Some(5.0),
                extract_mb_s: Some(800.0),
            }],
        };
        assert!(render_markdown_report(&report).contains("| `zip` | deflate | fast |"));
        assert_eq!(render_csv_report(&report).lines().count(), 2);
        assert!(render_html_report(&report).contains("test &lt;input&gt;"));
    }
}
