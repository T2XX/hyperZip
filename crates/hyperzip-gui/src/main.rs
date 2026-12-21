//! HyperZip V2.0 Native GPU-Accelerated Desktop Application entry point.
//! Standalone single-file Windows GUI executable (no console window, embedded icon)
//! with full native Windows Explorer right-click context menu action handling,
//! including cross-process multi-select coalescing so multiple selected files/folders
//! compress together into a single archive.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod fonts;
mod preview;

use app::{HyperZipApp, LaunchAction};
use hyperzip_win::shell_batch::coalesce_shell_batch;
use std::path::PathBuf;
use std::time::Instant;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/hyperzip.png");

/// Clean up accidental trailing quote if Windows Shell passed a drive root like `"D:\"`.
fn sanitize_arg_path(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.exists() {
        return p;
    }
    let trimmed = raw.trim_matches('"');
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        PathBuf::from(format!("{trimmed}\\"))
    } else {
        PathBuf::from(trimmed)
    }
}

/// Collect one or more trailing non-flag path arguments starting at `args[start..]`.
fn collect_path_args(args: &[String], start: usize) -> (Vec<PathBuf>, usize) {
    let mut paths = Vec::new();
    let mut idx = start;
    while idx < args.len() && !args[idx].starts_with('-') {
        paths.push(sanitize_arg_path(&args[idx]));
        idx += 1;
    }
    (paths, idx)
}

fn parse_launch_action() -> LaunchAction {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let mut action = LaunchAction::Normal;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--portable" => {
                std::env::set_var("HYPERZIP_PORTABLE", "1");
                i += 1;
            }
            "--register-shell" => {
                return LaunchAction::RegisterShellSilent;
            }
            "--unregister-shell" => {
                return LaunchAction::UnregisterShellSilent;
            }
            "--smart-extract" => {
                if let Some(p) = args.get(i + 1) {
                    action = LaunchAction::SmartExtract(sanitize_arg_path(p));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--extract-here" => {
                if let Some(p) = args.get(i + 1) {
                    action = LaunchAction::ExtractHere(sanitize_arg_path(p));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--extract-to" => {
                if let Some(p) = args.get(i + 1) {
                    action = LaunchAction::ExtractTo(sanitize_arg_path(p));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--add-zip" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::QuickAddZip(paths);
                }
                i = next;
            }
            "--add-7z" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::QuickAdd7z(paths);
                }
                i = next;
            }
            "--add-dialog" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::AddDialog(paths);
                }
                i = next;
            }
            "--hash" => {
                if let Some(p) = args.get(i + 1) {
                    action = LaunchAction::HashFile(sanitize_arg_path(p));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            other if !other.starts_with('-') => {
                action = LaunchAction::OpenPath(sanitize_arg_path(other));
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    action
}

fn main() -> eframe::Result<()> {
    let launch_instant = Instant::now();
    let mut launch_action = parse_launch_action();

    // Headless shell registration helper & cross-process multi-select batch coalescing
    match launch_action {
        LaunchAction::RegisterShellSilent => {
            if let Ok(exe) = std::env::current_exe() {
                let dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));
                let cli = dir.join("hzip.exe");
                let dll = dir.join("hyperzip_shell.dll");
                let dll_opt = if dll.exists() { Some(dll.as_path()) } else { None };
                let _ = hyperzip_win::shell_reg::register_shell_integration(
                    &exe, &cli, dll_opt, true,
                );
            }
            return Ok(());
        }
        LaunchAction::UnregisterShellSilent => {
            let _ = hyperzip_win::shell_reg::unregister_shell_integration();
            return Ok(());
        }
        LaunchAction::QuickAddZip(paths) => match coalesce_shell_batch("add_zip", paths) {
            Some(merged) => launch_action = LaunchAction::QuickAddZip(merged),
            None => return Ok(()), // Sibling process joined Leader's batch; exit silently
        },
        LaunchAction::QuickAdd7z(paths) => match coalesce_shell_batch("add_7z", paths) {
            Some(merged) => launch_action = LaunchAction::QuickAdd7z(merged),
            None => return Ok(()),
        },
        LaunchAction::AddDialog(paths) => match coalesce_shell_batch("add_dialog", paths) {
            Some(merged) => launch_action = LaunchAction::AddDialog(merged),
            None => return Ok(()),
        },
        LaunchAction::ExtractTo(archive) => {
            let mut dlg = rfd::FileDialog::new().set_title("HyperZip — 选择解压目标文件夹");
            if let Some(parent) = archive.parent() {
                dlg = dlg.set_directory(parent);
            }
            if let Some(dest) = dlg.pick_folder() {
                launch_action = LaunchAction::ExtractToDest { archive, dest };
            } else {
                // User cancelled folder selection
                return Ok(());
            }
        }
        _ => {}
    }

    let is_quick_shell_task = matches!(
        launch_action,
        LaunchAction::SmartExtract(_)
            | LaunchAction::ExtractHere(_)
            | LaunchAction::ExtractToDest { .. }
            | LaunchAction::QuickAddZip(_)
            | LaunchAction::QuickAdd7z(_)
    );

    let window_title = match &launch_action {
        LaunchAction::SmartExtract(_) => "HyperZip V2.0 — 智能解压",
        LaunchAction::ExtractHere(_) => "HyperZip V2.0 — 解压到当前文件夹",
        LaunchAction::ExtractToDest { .. } => "HyperZip V2.0 — 解压到指定文件夹",
        LaunchAction::QuickAddZip(_) => "HyperZip V2.0 — 快速压缩 (.zip)",
        LaunchAction::QuickAdd7z(_) => "HyperZip V2.0 — 极限压缩 (.7z)",
        LaunchAction::HashFile(_) => "HyperZip V2.0 — 哈希校验",
        _ => "HyperZip V2.0 — 极致性能多格式压缩与解压工具",
    };

    let initial_size = if is_quick_shell_task {
        [560.0, 240.0]
    } else {
        [1180.0, 740.0]
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(window_title)
        .with_inner_size(initial_size)
        .with_min_inner_size(if is_quick_shell_task {
            [460.0, 200.0]
        } else {
            [800.0, 520.0]
        })
        .with_drag_and_drop(true);

    if let Ok(icon) = eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "HyperZip V2.0",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(HyperZipApp::new(cc, launch_action, launch_instant)))
        }),
    )
}
