//! HyperZip Native GPU-Accelerated Desktop Application entry point.
//! Standalone single-file Windows GUI executable (no console window, embedded icon)
//! with full native Windows Explorer right-click context menu action handling,
//! including cross-process multi-select coalescing so multiple selected files/folders
//! compress together into a single archive.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod ui;
use hyperzip_gui::filter;

use app::{HyperZipApp, LaunchAction};
use hyperzip_win::shell_batch::coalesce_shell_batch;
use std::path::PathBuf;
use std::time::Instant;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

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

/// Collect every trailing bare (non-flag) path argument. Windows passes dropped files as a
/// sequence of free path tokens, so this lets the launch parser capture a multi-selection
/// dropped onto `HyperZip.exe` as a batch instead of only using the last one.
fn collect_bare_paths_tail(args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .skip_while(|a| a.starts_with('-'))
        .map(|a| sanitize_arg_path(a))
        .collect()
}

fn parse_launch_action() -> LaunchAction {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let mut action = LaunchAction::Normal;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--portable" => {
                hyperzip_core::config::set_portable_mode(true);
                i += 1;
            }
            "--register-shell" => {
                return LaunchAction::RegisterShellSilent;
            }
            "--unregister-shell" => {
                return LaunchAction::UnregisterShellSilent;
            }
            "--smart-extract" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::SmartExtract(paths);
                }
                i = next;
            }
            "--extract-here" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::ExtractHere(paths);
                }
                i = next;
            }
            "--extract-to" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::ExtractTo(paths);
                }
                i = next;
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
            "--add-each-zip" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::QuickAddEachZip(paths);
                }
                i = next;
            }
            "--add-each-7z" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::QuickAddEach7z(paths);
                }
                i = next;
            }
            "--extract-each" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::ExtractEach(paths);
                }
                i = next;
            }
            "--convert-to-7z" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::ConvertBatchTo7z(paths);
                }
                i = next;
            }
            "--convert-to-tar-zst" | "--convert-to-tar.zst" => {
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::ConvertBatchToTarZst(paths);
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
                let (paths, next) = collect_path_args(&args, i + 1);
                if !paths.is_empty() {
                    action = LaunchAction::HashFiles(paths);
                }
                i = next;
            }
            other if !other.starts_with('-') => {
                // Collect the whole trailing run of bare paths (a Windows drag-and-drop multi-selection).
                // Classify the batch below so dropping loose files opens the "compress these"
                // dialog rather than being misinterpreted as "open as archive".
                let paths = collect_bare_paths_tail(&args[i..]);
                action = LaunchAction::OpenPaths(paths);
                i = args.len();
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

    // 用户语言需要在创建窗口 / 弹出原生对话框之前确定，否则初始标题会固定成简体中文。
    let boot_cfg = hyperzip_core::config::HyperConfig::load();
    let ui_lang = boot_cfg.language;

    // Headless shell registration helper & cross-process multi-select batch coalescing
    match launch_action {
        LaunchAction::RegisterShellSilent => {
            if let Ok(exe) = std::env::current_exe() {
                let dir = exe.parent().unwrap_or_else(|| std::path::Path::new("."));
                let cli = dir.join("hzip.exe");
                let dll = dir.join("hyperzip_shell.dll");
                let dll_opt = if dll.exists() {
                    Some(dll.as_path())
                } else {
                    None
                };
                let cfg = hyperzip_core::config::HyperConfig::load();
                let builtin: Vec<hyperzip_win::shell_reg::BuiltinItemOverride> = cfg
                    .shell_builtin_overrides
                    .iter()
                    .map(|o| hyperzip_win::shell_reg::BuiltinItemOverride {
                        verb: o.verb.clone(),
                        enabled: o.enabled,
                        order: o.order,
                        submenu: o.submenu.clone(),
                    })
                    .collect();
                let custom: Vec<hyperzip_win::shell_reg::CustomMenuItem> = cfg
                    .shell_custom_items
                    .iter()
                    .filter(|it| it.enabled)
                    .map(|it| hyperzip_win::shell_reg::CustomMenuItem {
                        verb: it.verb.clone(),
                        label: it.label.clone(),
                        icon: it.icon.clone(),
                        command: it.command.clone(),
                        files_only: it.files_only,
                        submenu: it.submenu.clone(),
                    })
                    .collect();
                let _ = hyperzip_win::shell_reg::register_shell_integration(
                    &exe, &cli, dll_opt, true, &builtin, &custom,
                );
                let _ = hyperzip_win::shell_reg::set_active_exe(&exe);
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
        LaunchAction::QuickAddEachZip(paths) => match coalesce_shell_batch("add_each_zip", paths) {
            Some(merged) => launch_action = LaunchAction::QuickAddEachZip(merged),
            None => return Ok(()),
        },
        LaunchAction::QuickAddEach7z(paths) => match coalesce_shell_batch("add_each_7z", paths) {
            Some(merged) => launch_action = LaunchAction::QuickAddEach7z(merged),
            None => return Ok(()),
        },
        LaunchAction::AddDialog(paths) => match coalesce_shell_batch("add_dialog", paths) {
            Some(merged) => launch_action = LaunchAction::AddDialog(merged),
            None => return Ok(()),
        },
        LaunchAction::ExtractEach(paths) => match coalesce_shell_batch("extract_each", paths) {
            Some(merged) => launch_action = LaunchAction::ExtractEach(merged),
            None => return Ok(()),
        },
        LaunchAction::SmartExtract(paths) => match coalesce_shell_batch("smart_extract", paths) {
            Some(merged) => launch_action = LaunchAction::SmartExtract(merged),
            None => return Ok(()),
        },
        LaunchAction::ConvertBatchTo7z(paths) => match coalesce_shell_batch("convert_7z", paths) {
            Some(merged) => launch_action = LaunchAction::ConvertBatchTo7z(merged),
            None => return Ok(()),
        },
        LaunchAction::ConvertBatchToTarZst(paths) => {
            match coalesce_shell_batch("convert_tar_zst", paths) {
                Some(merged) => launch_action = LaunchAction::ConvertBatchToTarZst(merged),
                None => return Ok(()),
            }
        }
        LaunchAction::ExtractTo(archives) if !archives.is_empty() => {
            let archive = archives[0].clone();
            let lang = ui_lang;
            let mut dlg = rfd::FileDialog::new().set_title(crate::ui::i18n::tr(
                lang,
                crate::ui::i18n::Msg::PickDestFolderTitle,
            ));
            if let Some(parent) = archive.parent() {
                dlg = dlg.set_directory(parent);
            }
            if let Some(dest) = dlg.pick_folder() {
                launch_action = LaunchAction::ExtractToDest { archives, dest };
            } else {
                // User cancelled folder selection
                return Ok(());
            }
        }
        _ => {}
    }

    // 用户勾选过的扩展名在每次正常启动时重新绑定当前可执行文件，
    // 使升级 / 移动安装目录后默认打开方式依然指向本程序。
    if matches!(launch_action, LaunchAction::Normal) && !boot_cfg.default_archive_exts.is_empty() {
        if let Ok(exe) = std::env::current_exe() {
            for ext in &boot_cfg.default_archive_exts {
                let _ = hyperzip_win::shell_reg::set_default_for_extension(ext, &exe);
            }
        }
    }

    let is_quick_shell_task = matches!(
        launch_action,
        LaunchAction::SmartExtract(_)
            | LaunchAction::ExtractHere(_)
            | LaunchAction::ExtractToDest { .. }
            | LaunchAction::QuickAddZip(_)
            | LaunchAction::QuickAdd7z(_)
            | LaunchAction::QuickAddEachZip(_)
            | LaunchAction::QuickAddEach7z(_)
            | LaunchAction::ExtractEach(_)
    );

    let window_title = {
        use crate::ui::i18n::{tr, Msg};
        let lang = ui_lang;
        let tail = match &launch_action {
            LaunchAction::SmartExtract(_) => tr(lang, Msg::LaunchTitleSmartExtract),
            LaunchAction::ExtractHere(_) => tr(lang, Msg::LaunchTitleExtractHere),
            LaunchAction::ExtractToDest { .. } => tr(lang, Msg::LaunchTitleExtractTo),
            LaunchAction::QuickAddZip(_) => tr(lang, Msg::LaunchTitleQuickZip),
            LaunchAction::QuickAdd7z(_) => tr(lang, Msg::LaunchTitleQuick7z),
            LaunchAction::HashFiles(_) => tr(lang, Msg::LaunchTitleHash),
            _ => tr(lang, Msg::LaunchTitleGeneric),
        };
        // LaunchTitle* 文案自带「HyperZip — 」前缀，直接使用，
        // 避免再次拼接出现「HyperZip — HyperZip — …」的重复标题。
        tail.to_string()
    };

    let initial_size = if is_quick_shell_task {
        [560.0, 270.0]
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
        .with_drag_and_drop(true)
        .with_transparent(true);

    // Quick-task popups use their own storage id so they never inherit the persisted
    // geometry of the full-size main window (which made them open as huge empty frames).
    if is_quick_shell_task {
        viewport = viewport.with_app_id("hyperzip-quick-task");
    }

    if let Ok(icon) = eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        // Explorer quick-task popups must stay compact on every launch — restoring the
        // persisted main-window geometry would stretch them to the full GUI size.
        persist_window: !is_quick_shell_task,
        ..Default::default()
    };

    eframe::run_native(
        "HyperZip",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(HyperZipApp::new(
                cc,
                launch_action,
                launch_instant,
            )))
        }),
    )
}
