use super::button::{btn, Btn};
use super::palette::Palette;
use egui::{Color32, Context, CornerRadius, Id, Margin, RichText, Stroke};

pub fn window_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(pal.overlay)
        .stroke(Stroke::new(1.0_f32, pal.border_strong))
        .corner_radius(CornerRadius::same(pal.radius_lg))
        .inner_margin(Margin::same(14))
        .shadow(egui::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: if pal.dark {
                Color32::from_black_alpha(140)
            } else {
                Color32::from_black_alpha(60)
            },
        })
}

/// Standard-aligned modal header (`.hz-modal-header`): left-aligned headline
/// title with a secondary close button on the right. Returns true on close.
pub fn modal_header(ui: &mut egui::Ui, pal: &Palette, title: &str, close_label: &str) -> bool {
    let mut close_clicked = false;
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, 32.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(RichText::new(title).heading().strong().color(pal.text));
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 32.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if btn(ui, pal, Btn::new(close_label)).clicked() {
                        close_clicked = true;
                    }
                },
            );
        },
    );
    close_clicked
}

/// 弹窗底部操作行：固定行高 + 右对齐按钮。
///
/// 必须走这里而不是直接 `ui.with_layout(right_to_left(Align::Center))`：右对齐行会
/// 在弹窗剩余的可用高度里纵向居中，于是把只有一两行内容的小弹窗撑成一大片空白。
pub fn modal_actions(ui: &mut egui::Ui, add_buttons: impl FnOnce(&mut egui::Ui)) {
    let row_h = ui.spacing().interact_size.y.max(32.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        egui::Layout::right_to_left(egui::Align::Center),
        add_buttons,
    );
}

/// Single shared Lite popup shell (`.hz-modal` chrome): a centered, fixed,
/// non-movable overlay window with the standard frame padding (16px horizontal
/// / 12px vertical). Every Lite popup must route through this — directly for
/// popups with custom headers, or via [`modal`] for the standard title/close
/// header — so all margins stay in sync. `add_contents` receives the padded
/// body ui; `width` is the exact outer window width.
pub fn modal_shell(
    ctx: &Context,
    id: &'static str,
    pal: &Palette,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Window::new(id)
        .id(Id::new(id))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .movable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(width)
        // egui `Window` 默认高度是 420：小弹窗（单行输入、确认提示）会被撑成一大块空白。
        // 这里让高度从最小值起步、按内容自动增长。
        .default_height(1.0)
        .frame(window_frame(pal).inner_margin(Margin::symmetric(16, 12)))
        .show(ctx, add_contents);
}

/// Encapsulated Standard modal popup (`.hz-modal` + `.hz-modal-header`): the
/// shared [`modal_shell`] chrome plus a title/close header with the shared
/// 8px gap between header and content. Returns `true` when the header close
/// button was clicked.
pub fn modal(
    ctx: &Context,
    id: &'static str,
    pal: &Palette,
    title: &str,
    close_label: &str,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut close_clicked = false;
    modal_shell(ctx, id, pal, width, |ui| {
        close_clicked = modal_header(ui, pal, title, close_label);
        ui.add_space(8.0);
        add_contents(ui);
    });
    close_clicked
}

/// Standard-aligned modal width: 92vw capped at `max_w`, floored at 280.
pub fn modal_width(ctx: &Context, max_w: f32) -> f32 {
    (ctx.screen_rect().width() * 0.92).min(max_w).max(280.0)
}

/// Standard-aligned modal body max height: 86vh minus reserved header/footer.
#[allow(dead_code)]
pub fn modal_body_max_height(ctx: &Context, reserve_h: f32) -> f32 {
    (ctx.screen_rect().height() * 0.86 - reserve_h).max(140.0)
}
