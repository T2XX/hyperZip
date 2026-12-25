//! HyperZip UI layer (egui / eframe).
//!
//! All visual components live in this folder for easy customization:
//! - main_window.rs / toolbar.rs / panels.rs / adv_search.rs / browser_actions.rs — Main window layout and interactions
//! - dialogs.rs + dialogs/ — Modal dialogs split by domain
//! - quick_task.rs — Compact progress window for Explorer right-click quick actions
//! - table.rs      — 1M-entry virtual-scrolling archive entry table
//! - preview.rs    — Built-in lightweight previewer (code, JSON, Markdown, images, Hex)
//! - fonts.rs      — System CJK & UI font loader

mod adv_search;
mod batch_convert;
mod browser_actions;
pub mod dialogs;
pub mod fonts;
pub mod i18n;
mod main_window;
mod panels;
pub mod preview;
pub mod queue_panel;
pub mod quick_task;
pub mod table;
pub mod theme;
mod toolbar;

use crate::app::*;
use hyperzip_core::config::Language;
use i18n::{tr, Msg};

#[derive(Clone, Copy)]
enum AdvTopAction {
    Diff,
    AddFiles,
    AddFolder,
    Hash,
    ExtractQueue,
    Repack,
    BatchConvert,
    Recovery,
}

/// 面包屑中的一个路径段：可点击的文本标签，悬停时显示手型光标与下划线高亮。
fn crumb_label(ui: &mut Ui, pal: &theme::Palette, text: &str, is_root: bool) -> egui::Response {
    let mut rich = RichText::new(text).size(12.5);
    rich = if is_root {
        rich.strong().color(pal.text)
    } else {
        rich.color(pal.text_muted)
    };
    let resp = ui
        .add(egui::Label::new(rich).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().line_segment(
            [resp.rect.left_bottom(), resp.rect.right_bottom()],
            egui::Stroke::new(1.0_f32, pal.accent),
        );
    }
    resp
}
