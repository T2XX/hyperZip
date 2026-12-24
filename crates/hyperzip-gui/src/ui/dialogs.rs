//! Modal dialog renderers (Compress, Hash, Recovery, Vault, Settings, Password Prompt).

use crate::app::*;
use crate::ui::i18n::{tr, Language, Msg};
use crate::ui::theme;

const ACCENT_CHOICES: [(&str, &str); 9] = [
    ("Fluent 蓝", "#0f6cbd"),
    ("Nord 霜蓝", "#88c0d0"),
    ("Mocha 薰衣草紫", "#cba6f7"),
    ("Ocean 海风青", "#0ea5e9"),
    ("Paper 陶土橙", "#c26d3a"),
    ("活力绿", "#16a34a"),
    ("玫红", "#ec4899"),
    ("珊瑚红", "#f43f5e"),
    ("中性灰", "#64748b"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaterialChoice {
    Acrylic,
    Mica,
    MicaAlt,
    None,
}

/// Compress-dialog format pills: the first three are shown as primary pills,
/// the rest inside 高级选项.
const COMPRESS_FORMATS: &[(&str, &str)] = &[
    ("ZIP", ".zip"),
    ("7Z", ".7z"),
    ("TAR.ZST", ".tar.zst"),
    ("TAR.GZ", ".tar.gz"),
    ("TAR.XZ", ".tar.xz"),
    ("TAR.BZ2", ".tar.bz2"),
    ("TAR.BR", ".tar.br"),
    ("TAR", ".tar"),
];

/// Number of primary format pills (rest live under advanced options).
const COMPRESS_PRIMARY_FORMATS: usize = 3;

/// Extension aliases (short forms included), longest first to avoid mismatches.
const COMPRESS_EXT_ALIASES: &[(&str, usize)] = &[
    (".tar.br", 6),
    (".tar.bz2", 5),
    (".tar.zst", 2),
    (".tar.gz", 3),
    (".tar.xz", 4),
    (".zip", 0),
    (".7z", 1),
    (".tar", 7),
    (".tbr", 6),
    (".tzst", 2),
    (".tgz", 3),
    (".txz", 4),
    (".tbz2", 5),
];

fn detect_compress_format(out: &str) -> Option<usize> {
    let lower = out.trim().to_lowercase();
    COMPRESS_EXT_ALIASES
        .iter()
        .find(|(ext, _)| lower.ends_with(ext))
        .map(|(_, idx)| *idx)
}

fn replace_output_ext(out: &str, new_ext: &str) -> String {
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    for (ext, _) in COMPRESS_EXT_ALIASES {
        if lower.ends_with(ext) {
            return format!("{}{}", &trimmed[..trimmed.len() - ext.len()], new_ext);
        }
    }
    format!("{trimmed}{new_ext}")
}

/// One encoder available for a given archive format, with its supported level range.
struct CodecSpec {
    codec: CodecChoice,
    label: &'static str,
    min: i32,
    max: i32,
    def: i32,
}

impl CodecSpec {
    /// `true` when this encoder has no level knob (Store): the slider is disabled.
    fn is_store(&self) -> bool {
        self.max == 0
    }
}

const ZIP_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Deflate, label: "Deflate", min: 0, max: 9, def: 6 },
    CodecSpec { codec: CodecChoice::Zstd, label: "Zstd", min: 1, max: 19, def: 3 },
    CodecSpec { codec: CodecChoice::BZip2, label: "BZip2", min: 1, max: 9, def: 6 },
    CodecSpec { codec: CodecChoice::Store, label: "Store", min: 0, max: 0, def: 0 },
];

const SEVEN_Z_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Lzma2, label: "LZMA2", min: 0, max: 9, def: 5 },
    CodecSpec { codec: CodecChoice::Lzma, label: "LZMA", min: 0, max: 9, def: 5 },
    CodecSpec { codec: CodecChoice::Zstd, label: "Zstd", min: 1, max: 19, def: 3 },
    CodecSpec { codec: CodecChoice::BZip2, label: "BZip2", min: 1, max: 9, def: 6 },
    CodecSpec { codec: CodecChoice::Ppmd, label: "PPMd", min: 0, max: 9, def: 5 },
    CodecSpec { codec: CodecChoice::Store, label: "Store", min: 0, max: 0, def: 0 },
];

const TAR_ZST_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Zstd, label: "Zstd", min: 1, max: 22, def: 9 },
];
const TAR_GZ_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Deflate, label: "Deflate / Gzip", min: 0, max: 9, def: 6 },
];
const TAR_XZ_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Lzma2, label: "LZMA2 / XZ", min: 0, max: 9, def: 6 },
];
const TAR_BZ2_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::BZip2, label: "BZip2", min: 1, max: 9, def: 6 },
];
const TAR_BR_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Store, label: "Brotli", min: 0, max: 11, def: 6 },
];
const TAR_CODECS: &[CodecSpec] = &[
    CodecSpec { codec: CodecChoice::Store, label: "Store", min: 0, max: 0, def: 0 },
];

/// Encoders available for one compress-dialog format pill, so unsupported
/// combinations can never be selected.
fn codec_specs_for_format(format_idx: usize) -> &'static [CodecSpec] {
    match format_idx {
        0 => ZIP_CODECS,
        1 => SEVEN_Z_CODECS,
        2 => TAR_ZST_CODECS,
        3 => TAR_GZ_CODECS,
        4 => TAR_XZ_CODECS,
        5 => TAR_BZ2_CODECS,
        6 => TAR_BR_CODECS,
        _ => TAR_CODECS,
    }
}

impl MaterialChoice {
    fn from_config(cfg: &HyperConfig) -> Self {
        match theme::effective_material(cfg) {
            theme::WindowMaterial::Mica => MaterialChoice::Mica,
            theme::WindowMaterial::MicaAlt => MaterialChoice::MicaAlt,
            theme::WindowMaterial::Acrylic => MaterialChoice::Acrylic,
            theme::WindowMaterial::None => MaterialChoice::None,
        }
    }

    fn config_value(self) -> &'static str {
        match self {
            MaterialChoice::Mica => "mica",
            MaterialChoice::MicaAlt => "mica-alt",
            MaterialChoice::Acrylic => "acrylic",
            MaterialChoice::None => "none",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TintChoice {
    Default,
    Accent,
    DeepBlue,
    Frost,
    WarmPaper,
}

impl TintChoice {
    fn from_config(cfg: &HyperConfig) -> Self {
        match cfg.theme_tint.trim().to_ascii_lowercase().as_str() {
            "accent" | "follow-accent" | "follow_accent" => TintChoice::Accent,
            "deep-blue" | "deep_blue" | "deepblue" => TintChoice::DeepBlue,
            "frost" => TintChoice::Frost,
            "warm-paper" | "warm_paper" | "paper" => TintChoice::WarmPaper,
            _ => TintChoice::Default,
        }
    }

    fn config_value(self) -> &'static str {
        match self {
            TintChoice::Default => "default",
            TintChoice::Accent => "accent",
            TintChoice::DeepBlue => "deep-blue",
            TintChoice::Frost => "frost",
            TintChoice::WarmPaper => "warm-paper",
        }
    }
}

fn custom_accent_swatch(
    ui: &mut egui::Ui,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let center = rect.center();
    let painter = ui.painter();
    if selected {
        let ring = if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::from_rgb(26, 26, 26)
        };
        painter.circle_stroke(center, 14.0, egui::Stroke::new(2.0_f32, ring));
    }
    const WHEEL: [[u8; 3]; 12] = [
        [255, 87, 87],
        [255, 145, 77],
        [255, 196, 84],
        [180, 220, 90],
        [92, 200, 120],
        [64, 196, 176],
        [65, 170, 230],
        [96, 130, 240],
        [134, 110, 235],
        [190, 108, 228],
        [236, 96, 190],
        [245, 80, 130],
    ];
    let radius = 12.0_f32;
    for (i, rgb) in WHEEL.iter().enumerate() {
        let a0 = i as f32 * std::f32::consts::TAU / 12.0 - std::f32::consts::FRAC_PI_2;
        let a1 = (i + 1) as f32 * std::f32::consts::TAU / 12.0 - std::f32::consts::FRAC_PI_2;
        let pts = vec![
            center,
            center + egui::vec2(a0.cos() * radius, a0.sin() * radius),
            center + egui::vec2(a1.cos() * radius, a1.sin() * radius),
        ];
        painter.add(egui::Shape::convex_polygon(
            pts,
            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
            egui::Stroke::NONE,
        ));
    }
    painter.circle_filled(center, 5.2, Color32::from_black_alpha(110));
    let irect = egui::Rect::from_center_size(center, egui::vec2(12.0, 12.0));
    theme::paint_icon(painter, irect, theme::Icon::Palette, Color32::WHITE);
    if resp.hovered() {
        painter.circle_stroke(
            center,
            radius,
            egui::Stroke::new(2.0_f32, theme::with_alpha(Color32::WHITE, 0.45)),
        );
    }
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

fn parse_hash_targets(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(|line| line.trim().trim_matches('"'))
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn render_password_strength_bar(
    ui: &mut Ui,
    pal: &theme::Palette,
    password: &str,
    lang: hyperzip_core::config::Language,
) {
    let strength = hyperzip_core::evaluate_password_strength(password);
    let (bar_color, bar_frac) = match strength.level {
        hyperzip_core::PasswordStrength::VeryWeak => (pal.danger, strength.score as f32 / 100.0),
        hyperzip_core::PasswordStrength::Weak => (pal.warn, strength.score as f32 / 100.0),
        hyperzip_core::PasswordStrength::Fair => (pal.warn, strength.score as f32 / 100.0),
        hyperzip_core::PasswordStrength::Strong => (pal.ok, strength.score as f32 / 100.0),
        hyperzip_core::PasswordStrength::VeryStrong => (pal.ok, strength.score as f32 / 100.0),
    };
    ui.horizontal(|ui| {
        ui.add(
            egui::ProgressBar::new(bar_frac.max(0.05))
                .fill(bar_color)
                .corner_radius(egui::CornerRadius::same(pal.radius_xs))
                .desired_width(160.0)
                .text(format!(
                    "{} ({:.0} bits)",
                    strength.level.label(lang),
                    strength.entropy_bits
                )),
        );
        if strength.is_common_weak {
            ui.colored_label(pal.danger, tr(lang, Msg::CommonWeakPassword));
        }
    });
    if !strength.warnings.is_empty() {
        ui.colored_label(pal.warn, strength.warnings.join("；"));
    }
}

impl HyperZipApp {
    /// Reset the custom-preset encoder + level to the defaults valid for `format_idx`
    /// (Standard `setActiveFormat → syncCustomControls`).
    fn reset_codec_for_format(&mut self, format_idx: usize) {
        if let Some(first) = codec_specs_for_format(format_idx).first() {
            self.comp_codec = first.codec;
            self.comp_level = first.def;
        }
    }

    pub(crate) fn render_dialogs(&mut self, ctx: &Context) {
        let modal_active = self.dialog != ActiveDialog::None
            || self.pending_risk_entry.is_some()
            || self.pending_readonly_drop.is_some()
            || self.show_preview
            || self.adv_search_open
            || self.repack_modal_open
            || self.confirm_modal.is_some()
            || self.feedback_modal.is_some()
            || self.prompt_modal.is_some();
        let mut scrim_clicked = false;
        // Esc 关闭当前弹窗，语义与点击遮罩 / 取消按钮一致（预览窗口自行处理 Esc）。
        if modal_active && !self.show_preview && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.close_active_modals();
            return;
        }
        if modal_active {
            let screen = ctx.screen_rect();
            let scrim_alpha = if self.is_dark() { 0.45 } else { 0.28 };
            // Background keeps the scrim above the panels but permanently below the Middle-order
            // dialog windows; clicking it must never lift it on top of the dialog.
            egui::Area::new(egui::Id::new("hz_modal_scrim"))
                .order(egui::Order::Background)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let (rect, resp) =
                        ui.allocate_exact_size(screen.size(), egui::Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        theme::with_alpha(Color32::BLACK, scrim_alpha),
                    );
                    // 遮罩位于面板之上、弹窗窗口之下：点击落到遮罩上即代表点击了弹窗外部。
                    if resp.clicked() {
                        scrim_clicked = true;
                    }
                });
        }
        if scrim_clicked {
            // 点击弹窗外部等同点击「取消 / 关闭」按钮。
            self.close_active_modals();
        }
        match self.dialog {
            ActiveDialog::None => {}
            ActiveDialog::Compress => self.render_compress_dialog(ctx),
            ActiveDialog::Hash => self.render_hash_dialog(ctx),
            ActiveDialog::Recovery => self.render_recovery_dialog(ctx),
            ActiveDialog::Diff => self.render_diff_dialog(ctx),
            ActiveDialog::Settings => self.render_settings_dialog(ctx),
            ActiveDialog::PasswordPrompt => self.render_password_dialog(ctx),
            ActiveDialog::MissingVolumeRelocate => self.render_missing_volume_dialog(ctx),
            ActiveDialog::ExtractConflict => self.render_conflict_dialog(ctx),
        }
        self.render_risk_confirm_dialog(ctx);
        self.render_readonly_drop_dialog(ctx);
        self.render_preview_modal(ctx);
        self.render_scale_confirm_dialog(ctx);
        self.render_confirm_modal(ctx);
        self.render_feedback_modal(ctx);
        self.render_prompt_modal(ctx);
    }

    /// 点击弹窗外部（遮罩层）时关闭所有处于打开状态的弹窗，
    /// 语义与各弹窗的「取消 / 关闭」按钮一致。
    fn close_active_modals(&mut self) {
        // 通用弹窗（feedback / confirm / prompt）位于最上层：先只关闭它们。
        if self.confirm_modal.is_some() || self.feedback_modal.is_some() || self.prompt_modal.is_some()
        {
            self.confirm_modal = None;
            self.feedback_modal = None;
            self.prompt_modal = None;
            return;
        }
        self.pending_risk_entry = None;
        self.pending_readonly_drop = None;
        self.pending_conflict = None;
        self.pending_missing_volume = None;
        self.close_preview();
        self.adv_search_open = false;
        self.repack_modal_open = false;
        // 设置弹窗关闭前需检查右键菜单的未保存改动（与标准版一致）。
        if self.dialog == ActiveDialog::Settings {
            self.request_close_settings();
        } else {
            self.dialog = ActiveDialog::None;
        }
    }

    /// 关闭设置弹窗：若右键菜单存在未保存改动则需要用户确认（对齐标准版 `tryCloseSettings`）。
    pub(crate) fn request_close_settings(&mut self) {
        let dirty = self.config.shell_builtin_overrides != self.shell_overrides_snapshot;
        if !dirty {
            let _ = self.config.save();
            self.dialog = ActiveDialog::None;
            return;
        }
        let lang = self.config.language;
        self.confirm_modal = Some(ConfirmState {
            title: tr(lang, Msg::SettingsUnsavedTitle).to_string(),
            message: tr(lang, Msg::SettingsUnsavedBody).to_string(),
            action: ConfirmAction::DiscardShellChanges,
        });
    }

    /// Generic confirmation modal (Standard `showConfirm` parity).
    fn render_confirm_modal(&mut self, ctx: &Context) {
        let Some(state) = self.confirm_modal.as_ref() else {
            return;
        };
        let title = state.title.clone();
        let message = state.message.clone();
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut confirmed = false;
        let mut dismissed = false;
        let modal_w = theme::modal_width(ctx, 520.0);
        theme::modal_shell(ctx, "hz_dialog_confirm", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(ui, &pal, &title, tr(lang, Msg::BtnClose)) {
                dismissed = true;
            }
            ui.add_space(10.0);
            ui.label(RichText::new(message).size(13.0).color(pal.text));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnConfirm)).primary()).clicked() {
                    confirmed = true;
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                    dismissed = true;
                }
            });
        });
        if dismissed {
            self.confirm_modal = None;
            return;
        }
        if confirmed {
            let Some(state) = self.confirm_modal.take() else {
                return;
            };
            self.run_confirm_action(state.action);
        }
    }

    /// Execute the action attached to a confirmed generic modal.
    fn run_confirm_action(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DeleteEntries(paths) => {
                if let Some(arc) = self.current_path.clone() {
                    self.modify_archive_async(arc, Vec::new(), paths, None);
                }
            }
            ConfirmAction::ExtractAllAnyway => {
                let Some(arc) = self.current_path.clone() else {
                    return;
                };
                let Some(dest) = rfd::FileDialog::new().pick_folder() else {
                    return;
                };
                let smart = self.config.smart_extract_enabled;
                self.run_extract_for(arc, dest, smart, Vec::new());
            }
            ConfirmAction::SecurityBypass(req) => {
                self.spawn_extract_with_bypass(
                    req.archive_path,
                    req.dest,
                    req.smart,
                    req.selected_entries,
                    req.overwrite_policy,
                    true,
                );
            }
            ConfirmAction::DiscardShellChanges => {
                self.config.shell_builtin_overrides = self.shell_overrides_snapshot.clone();
                let _ = self.config.save();
                self.dialog = ActiveDialog::None;
            }
        }
    }

    /// Generic feedback modal (Standard `showFeedback` parity).
    fn render_feedback_modal(&mut self, ctx: &Context) {
        let Some(state) = self.feedback_modal.as_ref() else {
            return;
        };
        let title = state.title.clone();
        let message = state.message.clone();
        let is_error = state.is_error;
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut closed = false;
        let modal_w = theme::modal_width(ctx, 460.0);
        theme::modal_shell(ctx, "hz_dialog_feedback", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(ui, &pal, &title, tr(lang, Msg::BtnClose)) {
                closed = true;
            }
            ui.add_space(10.0);
            let color = if is_error { pal.danger } else { pal.text };
            ui.label(RichText::new(message).size(13.0).color(color));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnOk)).primary()).clicked() {
                    closed = true;
                }
            });
        });
        if closed {
            self.feedback_modal = None;
        }
    }

    /// Generic single-line prompt modal (Standard `showPrompt` parity).
    fn render_prompt_modal(&mut self, ctx: &Context) {
        let Some(state) = self.prompt_modal.as_ref() else {
            return;
        };
        let title = state.title.clone();
        let label = state.label.clone();
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut confirmed = false;
        let mut dismissed = false;
        let modal_w = theme::modal_width(ctx, 460.0);
        theme::modal_shell(ctx, "hz_dialog_prompt", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(ui, &pal, &title, tr(lang, Msg::BtnClose)) {
                dismissed = true;
            }
            ui.add_space(10.0);
            ui.label(RichText::new(label).size(12.5).color(pal.text_muted));
            ui.add_space(4.0);
            if let Some(state) = self.prompt_modal.as_mut() {
                let resp = ui.add(
                    theme::text_input(&mut state.value).desired_width(f32::INFINITY),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    confirmed = true;
                }
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnConfirm)).primary()).clicked() {
                    confirmed = true;
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                    dismissed = true;
                }
            });
        });
        if dismissed {
            self.prompt_modal = None;
            return;
        }
        if confirmed {
            let Some(state) = self.prompt_modal.take() else {
                return;
            };
            let value = state.value.trim().to_string();
            if value.is_empty()
                && matches!(&state.action, PromptAction::NewShellGroup(_))
            {
                return;
            }
            match state.action {
                PromptAction::NewShellGroup(verb) => {
                    if let Some(o) = self
                        .config
                        .shell_builtin_overrides
                        .iter_mut()
                        .find(|o| o.verb == verb)
                    {
                        o.submenu = value;
                    }
                    self.shell_new_group_for = None;
                }
                PromptAction::EditArchiveComment => {
                    if let Some(arc) = self.current_path.clone() {
                        self.modify_archive_async(
                            arc,
                            Vec::new(),
                            Vec::new(),
                            Some(Some(value)),
                        );
                    }
                }
            }
        }
    }


    /// 界面缩放变更后的确认弹窗：显示倒计时，用户未点击「保留」或超时则自动恢复上一挡位，
    /// 防止缩放挡位选错导致界面无法操作（类似 Windows 显示分辨率确认）。
    fn render_scale_confirm_dialog(&mut self, ctx: &Context) {
        let Some(pending) = self.pending_scale_confirm else {
            return;
        };
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let now = Instant::now();
        // true=保留, false=恢复
        let mut action: Option<bool> = None;
        if now >= pending.deadline {
            action = Some(false);
        } else {
            let remaining = pending.deadline.duration_since(now);
            // 以 100ms 间隔持续重绘（与 0.14s linear 过渡的进度条刷新频率对齐），
            // 此前按剩余时间只请求一次重绘，导致倒计时进度条长时间冻结后跳变（卡顿）。
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            let secs =
                remaining.as_secs() + if remaining.subsec_nanos() > 0 { 1 } else { 0 };
            let dark = self.is_dark();
            // 用 Area + Frame 而非 Window：Window 内部的 Resize 会缓存默认高度(420pt)，
            // 且 default_width 只覆盖宽度，导致弹窗被撑高、按钮行与进度条之间出现大片空白。
            egui::Area::new(egui::Id::new("hz_dialog_scale_confirm"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    theme::window_frame(&pal)
                        .inner_margin(egui::Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            // 面板宽 min(460px)、左右内边距 24px。
                            ui.set_width(412.0);
                            // `.hz-modal-header`：headline 字号 + semibold，仅标题。
                            ui.allocate_ui_with_layout(
                                egui::vec2(412.0, 32.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::ScaleConfirmTitle))
                                            .heading()
                                            .strong()
                                            .color(pal.text),
                                    );
                                },
                            );
                            ui.add_space(8.0);
                            // `.hz-field` 正文：13.5px。
                            ui.label(
                                RichText::new(
                                    tr(lang, Msg::ScaleConfirmDesc)
                                        .replace(
                                            "{pct}",
                                            &((pending.applied * 100.0).round() as i32)
                                                .to_string(),
                                        )
                                        .replace("{seconds}", &secs.to_string()),
                                )
                                .size(13.5)
                                .color(pal.text),
                            );
                            ui.add_space(8.0);
                            // `.hz-progress-track`：高 4px、胶囊圆角、背景 --hz-state-press、填充 --hz-accent。
                            let (bar_rect, _) = ui.allocate_exact_size(
                                egui::vec2(412.0, 4.0),
                                egui::Sense::hover(),
                            );
                            let pill = egui::CornerRadius::same(2);
                            let track = theme::with_alpha(
                                if dark { Color32::WHITE } else { Color32::BLACK },
                                if dark { 0.10 } else { 0.08 },
                            );
                            ui.painter().rect_filled(bar_rect, pill, track);
                            let mut fill = bar_rect;
                            fill.max.x = bar_rect.min.x
                                + bar_rect.width() * (remaining.as_secs_f32() / 10.0).clamp(0.0, 1.0);
                            ui.painter().rect_filled(fill, pill, pal.accent);
                            ui.add_space(8.0);
                            // `.hz-field-row`：右对齐、按钮间距 12px、主按钮在最右。
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::BtnKeepScale)).primary(),
                                )
                                .clicked()
                                {
                                    action = Some(true);
                                }
                                if theme::btn(
                                    ui,
                                    &pal,
                                    theme::Btn::new(tr(lang, Msg::BtnRevertScale)),
                                )
                                .clicked()
                                {
                                    action = Some(false);
                                }
                            });
                        });
                });
        }
        match action {
            Some(true) => {
                // 保留：持久化新缩放挡位
                self.pending_scale_confirm = None;
                let _ = self.config.save();
            }
            Some(false) => {
                // 恢复上一挡位
                let prev = pending.previous;
                self.pending_scale_confirm = None;
                self.config.ui_scale = prev;
                ctx.set_zoom_factor(prev);
                let _ = self.config.save();
                ctx.request_repaint();
            }
            None => {}
        }
    }

    /// Modal shown when the user drags files into an already-opened read-only container
    /// (e.g. `.rar`). Explains the constraint and offers three actions:
    ///   1. Repack original to .7z (without dropped files)
    ///   2. Repack original to .7z (with dropped files merged)
    ///   3. Cancel and compress the dropped files separately (default behavior)
    fn render_readonly_drop_dialog(&mut self, ctx: &Context) {
        let Some(dropped) = self.pending_readonly_drop.clone() else {
            return;
        };
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut keep_open = true;
        let mut choice: Option<ReadonlyDropChoice> = None;

        theme::modal_shell(ctx, "hz_dialog_readonly_dropped", &pal, 560.0, |ui| {
                ui.set_width(512.0);
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::ReadOnlyDroppedConfirmTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    keep_open = false;
                }
                ui.add_space(8.0);
                ui.label(RichText::new(tr(lang, Msg::ReadOnlyDroppedConfirmDesc)).color(pal.text));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        tr(lang, Msg::DroppedFileCount).replace("{count}", &dropped.len().to_string()),
                    )
                    .color(pal.text_muted),
                );
                for p in dropped.iter().take(6) {
                    ui.label(RichText::new(format!("  • {}", p.display())).small().color(pal.text_muted));
                }
                if dropped.len() > 6 {
                    ui.label(
                        RichText::new(
                            tr(lang, Msg::DroppedMoreItems)
                                .replace("{count}", &(dropped.len() - 6).to_string()),
                        )
                        .small()
                        .color(pal.text_subtle),
                    );
                }
                theme::settings_divider(ui, &pal);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnRepackNowWithDropped)).primary()).clicked() {
                        choice = Some(ReadonlyDropChoice::RepackWithDropped);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnRepackNow))).clicked() {
                        choice = Some(ReadonlyDropChoice::RepackAlone);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnKeepDroppedAside))).clicked() {
                        choice = Some(ReadonlyDropChoice::CompressSeparately);
                    }
                });
            });

        match choice {
            Some(ReadonlyDropChoice::RepackWithDropped) => {
                self.pending_readonly_drop = None;
                self.run_repack_to(hyperzip_core::ArchiveFormat::SevenZ, dropped);
            }
            Some(ReadonlyDropChoice::RepackAlone) => {
                self.pending_readonly_drop = None;
                self.run_repack_to(hyperzip_core::ArchiveFormat::SevenZ, Vec::new());
            }
            Some(ReadonlyDropChoice::CompressSeparately) | None => {
                if !keep_open || choice.is_some() {
                    self.pending_readonly_drop = None;
                    if matches!(choice, Some(ReadonlyDropChoice::CompressSeparately)) {
                        self.comp_output =
                            compute_unique_archive_path_for_many(&dropped, "zip")
                                .to_string_lossy()
                                .into_owned();
                        self.comp_inputs = dropped;
                        self.dialog = ActiveDialog::Compress;
                    }
                }
            }
        }
    }

    fn render_risk_confirm_dialog(&mut self, ctx: &Context) {
        let Some((entry_idx, report)) = self.pending_risk_entry.clone() else {
            return;
        };
        let mut keep_open = true;
        let mut proceed = false;
        let mut cancel = false;
        let mut silent_preview = false;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;

        theme::modal_shell(ctx, "hz_dialog_risk_confirm", &pal, 520.0, |ui| {
                ui.set_width(472.0);
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::RiskConfirmTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    keep_open = false;
                }
                ui.add_space(8.0);
                ui.colored_label(
                    pal.danger,
                    tr(lang, Msg::RiskDetected).replace(
                        "{summary}",
                        match lang {
                            Language::ZhCn => &report.summary_zh,
                            Language::EnUs | Language::JaJp => &report.summary_en,
                        },
                    ),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(tr(lang, Msg::RiskFilePathLabel)).color(pal.text_muted));
                ui.code(&report.safe_display_name);
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr(lang, Msg::RiskFilePathDesc))
                        .color(pal.text_muted),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::RiskCancelRecommended)).primary()).clicked() {
                        cancel = true;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::RiskSilentSession)))
                        .on_hover_text(tr(lang, Msg::RiskSilentSessionTip))
                        .clicked()
                    {
                        silent_preview = true;
                        proceed = true;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::RiskPreviewOnly))).clicked() {
                        proceed = true;
                    }
                });
            });

        if cancel || !keep_open {
            self.pending_risk_entry = None;
        } else if proceed {
            self.pending_risk_entry = None;
            if silent_preview {
                self.config.security.silent_risk_confirm = true;
                self.status_message = tr(lang, Msg::RiskSilentModeEnabled).to_string();
                self.status_is_error = false;
            }
            self.preview_entry(ctx, entry_idx);
        }
    }

    fn render_compress_dialog(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut header_close = false;
        let modal_w = theme::modal_width(ctx, 640.0);
        theme::modal_shell(ctx, "hz_dialog_compress", &pal, modal_w, |ui| {
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::CompressTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    header_close = true;
                }
                ui.add_space(8.0);
                // 窗口过矮时内容区内部滚动，标题与底部按钮始终可见
                ui.style_mut().spacing.scroll = egui::style::ScrollStyle::thin();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(theme::modal_body_max_height(ctx, 100.0))
                    .show(ui, |ui| {
                // 源文件 / 文件夹（复刻标准版：标签独立一行，行内仅 文件/文件夹 + 计数）
                ui.label(
                    RichText::new(tr(lang, Msg::LabelSources))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSelectFiles))).clicked() {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            self.comp_inputs.extend(files);
                            if self.comp_output.is_empty() {
                                if let Some(f) = self.comp_inputs.first() {
                                    self.comp_output = format!(
                                        "{}{}",
                                        f.display(),
                                        COMPRESS_FORMATS[self.comp_format_idx].1
                                    );
                                }
                            }
                        }
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSelectFolder))).clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            if self.comp_output.is_empty() {
                                self.comp_output = format!(
                                    "{}{}",
                                    dir.display(),
                                    COMPRESS_FORMATS[self.comp_format_idx].1
                                );
                            }
                            self.comp_inputs.push(dir);
                        }
                    }
                    ui.label(
                        RichText::new(
                            tr(lang, Msg::LabelSelectedCount).replace("{count}", &self.comp_inputs.len().to_string()),
                        )
                        .size(12.0)
                        .color(pal.text_muted),
                    );
                });

                ui.add_space(6.0);
                // 输出路径
                ui.label(
                    RichText::new(tr(lang, Msg::LabelOutputPath))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.add(
                        theme::text_input(&mut self.comp_output)
                            .desired_width(ui.available_width() - 100.0)
                            .hint_text(tr(lang, Msg::OutputPathHint)),
                    );
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                        let mut dlg = rfd::FileDialog::new();
                        for (name, exts) in
                            hyperzip_core::types::ArchiveFormat::save_dialog_formats()
                        {
                            dlg = dlg.add_filter(*name, *exts);
                        }
                        if let Some(p) = dlg.save_file() {
                            self.comp_output = p.to_string_lossy().into_owned();
                        }
                    }
                });

                ui.add_space(6.0);
                // 压缩格式（复刻标准版：ZIP / 7Z / TAR.ZST 胶囊，更多格式在高级选项内）
                ui.label(
                    RichText::new(tr(lang, Msg::LabelOutputFormat))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    let active = detect_compress_format(&self.comp_output)
                        .unwrap_or(self.comp_format_idx);
                    for (idx, (label, ext)) in
                        COMPRESS_FORMATS.iter().enumerate().take(COMPRESS_PRIMARY_FORMATS)
                    {
                        if theme::pill(ui, &pal, label, active == idx).clicked() {
                            self.comp_format_idx = idx;
                            self.reset_codec_for_format(idx);
                            if !self.comp_output.trim().is_empty() {
                                self.comp_output = replace_output_ext(&self.comp_output, ext);
                            }
                        }
                    }
                });
                ui.add_space(6.0);
                // 压缩预设（复刻标准版：极速 / 均衡 / 极限 / 自定义 胶囊 + 说明行）
                ui.label(
                    RichText::new(tr(lang, Msg::LabelPreset))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    let preset = self.comp_preset;
                    if theme::pill(ui, &pal, tr(lang, Msg::PresetFast), preset == CompressionPreset::Fast)
                        .clicked()
                    {
                        self.comp_preset = CompressionPreset::Fast;
                    }
                    if theme::pill(ui, &pal, tr(lang, Msg::PresetStandard), preset == CompressionPreset::Balanced)
                        .clicked()
                    {
                        self.comp_preset = CompressionPreset::Balanced;
                    }
                    if theme::pill(ui, &pal, tr(lang, Msg::PresetUltra), preset == CompressionPreset::Ultra)
                        .clicked()
                    {
                        self.comp_preset = CompressionPreset::Ultra;
                    }
                    if theme::pill(ui, &pal, tr(lang, Msg::PresetCustom), preset == CompressionPreset::Custom)
                        .clicked()
                    {
                        self.comp_preset = CompressionPreset::Custom;
                    }
                });
                let preset_detail = match self.comp_preset {
                    CompressionPreset::Fast => tr(lang, Msg::PresetDetailFast),
                    CompressionPreset::Balanced => tr(lang, Msg::PresetDetailBalanced),
                    CompressionPreset::Ultra => tr(lang, Msg::PresetDetailUltra),
                    CompressionPreset::Custom => tr(lang, Msg::PresetDetailCustom),
                };
                ui.label(RichText::new(preset_detail).size(11.5).color(pal.text_muted));

                // 自定义预设面板（复刻标准版 hz-custom-panel：编码算法 / 压缩等级 / 字典大小）
                if self.comp_preset == CompressionPreset::Custom {
                    ui.add_space(4.0);
                    let active_fmt = detect_compress_format(&self.comp_output)
                        .unwrap_or(self.comp_format_idx);
                    let specs = codec_specs_for_format(active_fmt);
                    // Keep the selected encoder valid for this format.
                    if !specs.iter().any(|s| s.codec == self.comp_codec) {
                        if let Some(first) = specs.first() {
                            self.comp_codec = first.codec;
                            self.comp_level = first.def;
                        }
                    }
                    let spec = specs
                        .iter()
                        .find(|s| s.codec == self.comp_codec)
                        .unwrap_or(&specs[0]);
                    self.comp_level = self.comp_level.clamp(spec.min, spec.max.max(spec.min));
                    egui::Frame::new()
                        .fill(pal.faint)
                        .stroke(egui::Stroke::new(1.0_f32, pal.border))
                        .corner_radius(egui::CornerRadius::same(pal.radius_sm))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::LabelAlgorithm))
                                        .size(12.0)
                                        .color(pal.text_muted),
                                );
                                let codec_opts: Vec<(CodecChoice, &str)> = specs
                                    .iter()
                                    .map(|s| (s.codec, s.label))
                                    .collect();
                                if let Some(codec) = theme::check_dropdown(
                                    ui,
                                    &pal,
                                    "custom_codec",
                                    124.0,
                                    self.comp_codec,
                                    &codec_opts,
                                ) {
                                    self.comp_codec = codec;
                                    if let Some(s) =
                                        specs.iter().find(|s| s.codec == codec)
                                    {
                                        self.comp_level = s.def;
                                    }
                                }
                            });
                            if self.comp_codec == CodecChoice::Zstd {
                                ui.label(
                                    RichText::new(tr(lang, Msg::ZipParallelCompatHint))
                                        .size(11.0)
                                        .color(pal.text_muted),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::LabelCompressLevel))
                                        .size(12.0)
                                        .color(pal.text_muted),
                                );
                                if spec.is_store() {
                                    // Store / Brotli 之外的“无等级”编码器：禁用滑块。
                                    let mut zero = 0.0_f32;
                                    ui.add_enabled(
                                        false,
                                        egui::Slider::new(&mut zero, 0.0..=0.0)
                                            .show_value(false),
                                    );
                                    ui.label(
                                        RichText::new(tr(lang, Msg::CompLevelStore))
                                            .size(11.5)
                                            .color(pal.text_muted),
                                    );
                                } else {
                                    let mut lvl = self.comp_level as f32;
                                    theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut lvl,
                                        spec.min as f32..=spec.max as f32,
                                        1.0,
                                        190.0,
                                        "",
                                        0,
                                    );
                                    self.comp_level = (lvl.round() as i32)
                                        .clamp(spec.min, spec.max);
                                    ui.label(
                                        RichText::new(format!("Lv.{}", self.comp_level))
                                            .size(11.5)
                                            .monospace()
                                            .color(pal.text_muted),
                                    );
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::LabelDictSize))
                                        .size(12.0)
                                        .color(pal.text_muted),
                                );
                                let mut dict = self.comp_dict_mb as f32;
                                theme::fluent_slider(
                                    ui,
                                    &pal,
                                    &mut dict,
                                    1.0..=128.0,
                                    1.0,
                                    190.0,
                                    " MB",
                                    0,
                                );
                                self.comp_dict_mb = dict.round().clamp(1.0, 128.0) as u32;
                            });
                        });
                }

                ui.add_space(6.0);
                // 高级选项（复刻标准版 details.hz-advanced）
                ui.collapsing(tr(lang, Msg::AdvancedOptions), |ui| {
                    ui.add_space(2.0);
                    // 更多归档格式
                    ui.label(
                        RichText::new(tr(lang, Msg::LabelMoreFormats))
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let active = detect_compress_format(&self.comp_output)
                            .unwrap_or(self.comp_format_idx);
                        for (idx, (label, ext)) in
                            COMPRESS_FORMATS.iter().enumerate().skip(COMPRESS_PRIMARY_FORMATS)
                        {
                            if theme::pill(ui, &pal, label, active == idx).clicked() {
                                self.comp_format_idx = idx;
                                self.reset_codec_for_format(idx);
                                if !self.comp_output.trim().is_empty() {
                                    self.comp_output = replace_output_ext(&self.comp_output, ext);
                                }
                            }
                        }
                    });

                    ui.add_space(6.0);
                    // 性能调度（CPU 核心）
                    ui.label(
                        RichText::new(tr(lang, Msg::LabelCoreSched))
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let mode = self.config.default_core_mode;
                        if theme::pill(ui, &pal, tr(lang, Msg::CoreModeAll), mode == CoreMode::All)
                            .clicked()
                        {
                            self.config.default_core_mode = CoreMode::All;
                        }
                        if theme::pill(
                            ui,
                            &pal,
                            tr(lang, Msg::CoreModePOnly),
                            mode == CoreMode::POnly,
                        )
                        .clicked()
                        {
                            self.config.default_core_mode = CoreMode::POnly;
                        }
                        if theme::pill(
                            ui,
                            &pal,
                            tr(lang, Msg::CoreModeEOnly),
                            mode == CoreMode::EOnly,
                        )
                        .clicked()
                        {
                            self.config.default_core_mode = CoreMode::EOnly;
                        }
                    });

                    ui.add_space(4.0);
                    ui.checkbox(&mut self.comp_smart_store, tr(lang, Msg::LabelSmartStore));
                    ui.checkbox(&mut self.comp_solid_cluster, tr(lang, Msg::LabelSolidCluster));
                    ui.checkbox(&mut self.comp_zip_mt_parallel, tr(lang, Msg::LabelZipParallel));

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr(lang, Msg::LabelExcludeRulesFull))
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                    ui.horizontal(|ui| {
                        ui.add(
                            theme::text_input(&mut self.comp_exclude)
                                .hint_text(tr(lang, Msg::ExcludeRulesPlaceholder))
                                .desired_width(ui.available_width() - 130.0),
                        );
                        // 常用排除 button
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCommonExclude)).small())
                            .on_hover_text(tr(lang, Msg::ExcludePrefillTip))
                            .clicked()
                        {
                            self.comp_exclude =
                                "target/, node_modules/, .git/, dist/, build/, *.tmp".to_string();
                        }
                    });

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr(lang, Msg::LabelArchiveComment))
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                    ui.add(theme::text_input(&mut self.comp_comment).desired_width(ui.available_width()));

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(lang, Msg::LabelSplitSize))
                                .size(12.5)
                                .color(pal.text_muted),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.comp_split_mb)
                                .range(0..=1_000_000)
                                .suffix(" MB"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(lang, Msg::LabelPar2Recovery))
                                .size(12.5)
                                .color(pal.text_muted),
                        );
                        let mut rec = self.comp_recovery_pct;
                        ui.add(egui::DragValue::new(&mut rec).range(0..=50).suffix(" %"));
                        self.comp_recovery_pct = rec;
                    });

                    ui.add_space(4.0);
                    ui.checkbox(&mut self.comp_privacy_mode, tr(lang, Msg::CheckboxPrivacyMode));
                    ui.checkbox(&mut self.comp_encrypt_headers, tr(lang, Msg::CheckboxEncryptHeaders));
                    ui.checkbox(&mut self.comp_delete_sources, tr(lang, Msg::CheckboxDeleteSources));
                });

                ui.add_space(6.0);
                // 加密（AES-256，可选）——复刻标准版：标签独立一行，密码框内嵌显示切换
                ui.label(
                    RichText::new(tr(lang, Msg::LabelEncryption))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    let gen_w = 216.0;
                    let inp_w = (ui.available_width() - gen_w - 8.0).max(160.0);
                    let pwd_resp = ui.add(
                        theme::text_input(&mut self.comp_password)
                            .password(!self.comp_show_password)
                            .hint_text(tr(lang, Msg::PasswordHintBlank))
                            .desired_width(inp_w),
                    );
                    // 输入框内右侧的显示/隐藏眼睛按钮（对齐标准版 hz-password-toggle）
                    let rect = pwd_resp.rect;
                    let eye_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.right() - 26.0, rect.center().y - 11.0),
                        egui::vec2(22.0, 22.0),
                    );
                    let eye_label = if self.comp_show_password { "🙈" } else { "👁" };
                    if ui
                        .put(
                            eye_rect,
                            egui::Button::new(RichText::new(eye_label).size(13.0))
                                .fill(Color32::TRANSPARENT)
                                .frame(false),
                        )
                        .clicked()
                    {
                        self.comp_show_password = !self.comp_show_password;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnGenerateRandomPassword)).small())
                        .on_hover_text(tr(lang, Msg::BtnGenerateRandomPasswordTip))
                        .clicked()
                    {
                        let pw = hyperzip_core::password::generate_strong_password(
                            &hyperzip_core::password::PasswordGenOptions::default(),
                        );
                        self.comp_password = pw.as_str().to_string();
                        self.comp_show_password = true;
                        ctx.copy_text(self.comp_password.clone());
                        self.status_message = tr(lang, Msg::RandomPasswordGeneratedCopied).to_string();
                        self.status_is_error = false;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnGeneratePassphrase)).small())
                        .on_hover_text(tr(lang, Msg::BtnGeneratePassphraseTip))
                        .clicked()
                    {
                        let pw = hyperzip_core::password::generate_strong_passphrase(
                            &hyperzip_core::password::PassphraseOptions {
                                words: 6,
                                separator: "-".to_string(),
                                include_number: true,
                                capitalize: false,
                            },
                        );
                        self.comp_password = pw.as_str().to_string();
                        self.comp_show_password = true;
                        ctx.copy_text(self.comp_password.clone());
                        self.status_message = tr(lang, Msg::PassphraseGeneratedCopied).to_string();
                        self.status_is_error = false;
                    }
                });

                if !self.comp_password.is_empty() {
                    let strength = hyperzip_core::evaluate_password_strength(&self.comp_password);
                    let (bar_color, bar_frac) = match strength.level {
                        hyperzip_core::PasswordStrength::VeryWeak => (pal.danger, strength.score as f32 / 100.0),
                        hyperzip_core::PasswordStrength::Weak => (pal.warn, strength.score as f32 / 100.0),
                        hyperzip_core::PasswordStrength::Fair => (pal.warn, strength.score as f32 / 100.0),
                        hyperzip_core::PasswordStrength::Strong => (pal.ok, strength.score as f32 / 100.0),
                        hyperzip_core::PasswordStrength::VeryStrong => (pal.ok, strength.score as f32 / 100.0),
                    };
                    // 与标准版一致：4px 细条 + 小字说明
                    ui.horizontal(|ui| {
                        let (track_rect, _) =
                            ui.allocate_exact_size(egui::vec2(120.0, 4.0), egui::Sense::hover());
                        let radius = egui::CornerRadius::same(pal.radius_xs);
                        ui.painter()
                            .rect_filled(track_rect, radius, pal.faint);
                        let fill_width = (track_rect.width() * bar_frac.max(0.05)).round();
                        let fill_rect = egui::Rect::from_min_size(
                            track_rect.min,
                            egui::vec2(fill_width, track_rect.height()),
                        );
                        ui.painter().rect_filled(fill_rect, radius, bar_color);
                        ui.label(
                            RichText::new(format!(
                                "{} · {:.0} bits",
                                strength.level.label(lang),
                                strength.entropy_bits
                            ))
                            .size(11.0)
                            .color(pal.text_muted),
                        );
                        if strength.is_common_weak {
                            ui.colored_label(pal.danger, tr(lang, Msg::CommonWeakPassword));
                        }
                    });
                    if !strength.warnings.is_empty() {
                        ui.colored_label(pal.warn, strength.warnings.join("；"));
                    }
                }
                // 与标准版一致：密码本开关始终可见、可随时切换（空密码时不会写入）
                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.comp_save_to_vault,
                    tr(lang, Msg::CheckboxSaveToVault),
                );

                    });

                // Align::Center makes a horizontal layout claim all remaining height,
                // stretching this window and leaving a blank band around the footer.
                // Standard modal has no divider line above the footer either.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnStartCompress)).primary()).clicked() {
                        self.run_compress();
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnEnqueue)))
                        .on_hover_text(tr(lang, Msg::BtnEnqueueTip))
                        .clicked()
                    {
                        self.enqueue_compress_from_dialog();
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                        self.dialog = ActiveDialog::None;
                    }
                });
            });
        if header_close {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_hash_dialog(&mut self, ctx: &Context) {
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut close_clicked = false;
        let modal_w = theme::modal_width(ctx, 920.0);
        let lang = self.config.language;
        theme::modal_shell(ctx, "hz_dialog_hash", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 48.0).max(280.0));
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::HashTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    close_clicked = true;
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr(lang, Msg::HashDesc))
                        .small()
                        .color(pal.text_muted),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut self.hash_target)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr(lang, Msg::HashTargetsHint)),
                );
                ui.horizontal_wrapped(|ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSelectFiles))).clicked() {
                        let picked = rfd::FileDialog::new().pick_files();
                        if let Some(paths) = picked {
                            let existing = parse_hash_targets(&self.hash_target);
                            let mut merged = existing;
                            for p in paths {
                                if !merged.contains(&p) {
                                    merged.push(p);
                                }
                            }
                            self.hash_target = merged
                                .iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join("\n");
                            self.run_hash_files(merged);
                        }
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnComputeHash)).primary()).clicked() {
                        let targets = parse_hash_targets(&self.hash_target);
                        if !targets.is_empty() {
                            self.run_hash_files(targets);
                        }
                    }
                    let has_archive = self.current_path.is_some();
                    let add_current = theme::btn(
                        ui,
                        &pal,
                        theme::Btn::new(tr(lang, Msg::BtnAddCurrentArchive)).enabled(has_archive),
                    );
                    let add_current = if has_archive {
                        add_current
                    } else {
                        add_current.on_hover_text(tr(lang, Msg::NeedArchiveFirst))
                    };
                    if add_current.clicked() {
                        if let Some(current) = self.current_path.clone() {
                            let mut merged = parse_hash_targets(&self.hash_target);
                            if !merged.contains(&current) {
                                merged.push(current);
                            }
                            self.hash_target = merged
                                .iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join("\n");
                        }
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnClear))).clicked() {
                        self.hash_target.clear();
                        self.hash_results.clear();
                    }
                });

                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(tr(lang, Msg::LabelManifestAlgo))
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                    let algo_opts = [
                        (HashAlgorithm::Sha256, "SHA-256"),
                        (HashAlgorithm::Blake3, "BLAKE3"),
                        (HashAlgorithm::Crc32, "CRC32"),
                    ];
                    if let Some(algo) = theme::check_dropdown(
                        ui,
                        &pal,
                        "hash_export_algo",
                        120.0,
                        self.hash_export_algo,
                        &algo_opts,
                    ) {
                        self.hash_export_algo = algo;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnExportManifest))).clicked()
                        && !parse_hash_targets(&self.hash_target).is_empty()
                    {
                        let algo = self.hash_export_algo;
                        if let Some(out) = rfd::FileDialog::new()
                            .set_file_name(format!("checksums.{}", algo.as_str()))
                            .save_file()
                        {
                            let targets = parse_hash_targets(&self.hash_target);
                            // 与标准版一致：清单导出放到后台线程，避免 UI 卡顿。
                            let tx = self.tx.clone();
                            self.busy = true;
                            self.taskbar.set_state(TaskbarState::Indeterminate);
                            std::thread::spawn(move || {
                                match hash::export_manifest(&targets, algo, &out, None) {
                                    Ok(files) => {
                                        let _ = tx.send(WorkerMsg::HashManifestExported {
                                            path: out,
                                            count: files.len(),
                                        });
                                    }
                                    Err(e) => {
                                        let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                    }
                                }
                            });
                        }
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnVerifyManifest))).clicked() {
                        if let Some(m) = rfd::FileDialog::new().pick_file() {
                            let tx = self.tx.clone();
                            self.busy = true;
                            std::thread::spawn(move || {
                                match hash::verify_manifest(&m, None, None) {
                                    Ok(rep) => {
                                        let _ = tx.send(WorkerMsg::ManifestDone(rep));
                                    }
                                    Err(e) => {
                                        let _ = tx.send(WorkerMsg::Error(e.to_string()));
                                    }
                                }
                            });
                        }
                    }
                });

                if !self.hash_results.is_empty() {
                    ui.add_space(8.0);
                    ui.strong(tr(lang, Msg::HashResultsCount).replace("{count}", &self.hash_results.len().to_string()));
                    for h in &self.hash_results {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                tr(lang, Msg::HashFileLine)
                                    .replace("{path}", &h.path.display().to_string())
                                    .replace("{size}", &fmt_bytes(h.size)),
                            )
                            .color(pal.text),
                        );
                        for (label, val) in [
                            ("BLAKE3", &h.blake3),
                            ("SHA-256", &h.sha256),
                            ("CRC32", &h.crc32),
                        ] {
                            ui.horizontal(|ui| {
                                ui.strong(format!("{label:<8}"));
                                ui.label(RichText::new(val).monospace().size(11.5));
                                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCopy)).small()).clicked() {
                                    ui.ctx().copy_text(val.clone());
                                }
                            });
                        }
                    }
                }

                if let Some(ref rep) = self.manifest_report {
                    ui.add_space(8.0);
                    ui.strong(
                        tr(lang, Msg::ManifestResults)
                            .replace("{passed}", &rep.passed.to_string())
                            .replace("{failed}", &rep.failed.to_string()),
                    );
                    for e in &rep.entries {
                        ui.label(format!(
                            "[{}] {}",
                            if e.ok { "OK" } else { "FAIL" },
                            e.file.display()
                        ));
                    }
                }
                ui.add_space(6.0);
            });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_recovery_dialog(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut close_clicked = false;
        let modal_w = theme::modal_width(ctx, 520.0);
        theme::modal_shell(ctx, "hz_dialog_recovery", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 48.0).max(280.0));
                if theme::modal_header(ui, &pal, tr(lang, Msg::RecoveryTitle), tr(lang, Msg::BtnClose)) {
                    close_clicked = true;
                }
                ui.add_space(8.0);

                ui.label(
                    RichText::new(tr(lang, Msg::RecoveryTargetLabel))
                        .size(12.5)
                        .color(pal.text_muted),
                );
                ui.add_space(2.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                            if let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    tr(lang, Msg::FilterArchives),
                                    hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                                )
                                .pick_file()
                            {
                                self.rec_target = p.to_string_lossy().into_owned();
                            }
                        }
                        let input_w = ui.available_width();
                        ui.add(
                            theme::text_input(&mut self.rec_target)
                                .desired_width(input_w)
                                .hint_text(tr(lang, Msg::RecoveryHint)),
                        );
                    },
                );

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (label_rect, _) =
                        ui.allocate_exact_size(egui::vec2(100.0, 24.0), egui::Sense::hover());
                    ui.painter().text(
                        label_rect.left_center(),
                        egui::Align2::LEFT_CENTER,
                        tr(lang, Msg::LabelRedundancy),
                        egui::FontId::new(12.5, egui::FontFamily::Proportional),
                        pal.text_muted,
                    );
                    let track_w = (ui.available_width() - 8.0 - 48.0).clamp(160.0, 420.0);
                    let mut redundancy = self.rec_redundancy as f32;
                    theme::fluent_slider(
                        ui,
                        &pal,
                        &mut redundancy,
                        5.0..=50.0,
                        1.0,
                        track_w,
                        "%",
                        0,
                    );
                    self.rec_redundancy = redundancy.round().clamp(5.0, 50.0) as u8;
                });

                if !self.rec_status.is_empty() {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(&self.rec_status)
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                }

                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnPar2Repair))).clicked()
                            && !self.rec_target.is_empty()
                        {
                            self.run_par2_repair(PathBuf::from(&self.rec_target));
                        }
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnPar2Verify))).clicked()
                            && !self.rec_target.is_empty()
                        {
                            self.run_par2_verify(PathBuf::from(&self.rec_target));
                        }
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnPar2Create)).primary()).clicked()
                            && !self.rec_target.is_empty()
                        {
                            self.run_par2_create(
                                PathBuf::from(&self.rec_target),
                                self.rec_redundancy,
                            );
                        }
                    },
                );
            });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_vault_panel(&mut self, ui: &mut egui::Ui, pal: &theme::Palette) {
        let lang = self.config.language;
        let mut require_hello = self.config.require_windows_hello_for_vault;
        if ui
            .checkbox(
                &mut require_hello,
                tr(lang, Msg::VaultRequireHello),
            )
            .changed()
        {
            let _ = self.apply_require_windows_hello(require_hello);
        }
        if self.vault_hello_available.is_none() {
            self.vault_hello_available = Some(PasswordVault::is_windows_hello_available());
        }
        let hello_available = self.vault_hello_available.unwrap_or(false);
        ui.add_space(2.0);
        if !hello_available {
            ui.colored_label(pal.warn, tr(lang, Msg::VaultHelloUnavailable));
        } else if !self.config.require_windows_hello_for_vault {
            ui.label(
                RichText::new(tr(lang, Msg::VaultHelloAvailable))
                    .size(12.0)
                    .color(pal.text_muted),
            );
        }
        ui.add_space(6.0);

        if self.config.require_windows_hello_for_vault && self.vault_unlocked {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::VaultUnlockedHint))
                        .small()
                        .color(pal.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnVaultLock)).small()).clicked() {
                        self.vault_unlocked = false;
                        self.vault_entries.clear();
                        self.vault_hello_status.clear();
                    }
                });
            });
            ui.add_space(6.0);
        }

        if self.config.require_windows_hello_for_vault && !self.vault_unlocked {
            ui.colored_label(
                pal.warn,
                tr(lang, Msg::VaultLockedHint),
            );
            ui.add_space(6.0);
            if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnHelloUnlock)).primary()).clicked() {
                match PasswordVault::verify_with_windows_hello(
                    tr(lang, Msg::HelloPrompt),
                ) {
                    Ok(()) => {
                        self.vault_unlocked = true;
                        self.vault_hello_status.clear();
                        self.vault_entries = PasswordVault::open_default()
                            .map(|v| v.list())
                            .unwrap_or_default();
                    }
                    Err(e) => {
                        self.vault_hello_status = tr(lang, Msg::HelloFailed).replace("{err}", &e.to_string());
                    }
                }
            }
            if !self.vault_hello_status.is_empty() {
                ui.colored_label(pal.danger, &self.vault_hello_status);
            }
            return;
        }

        ui.horizontal_wrapped(|ui| {
            ui.add(
                theme::text_input(&mut self.vault_new_label)
                    .hint_text(tr(lang, Msg::VaultNewLabelHint))
                    .desired_width(140.0),
            );
            ui.add(
                theme::text_input(&mut self.vault_new_password)
                    .password(!self.vault_show_password)
                    .hint_text(tr(lang, Msg::VaultPasswordHint))
                    .desired_width(150.0),
            );
            if theme::btn(
                ui,
                &pal,
                theme::Btn::new(tr(lang, Msg::BtnShow)).small().active(self.vault_show_password),
            )
            .on_hover_text(if self.vault_show_password { tr(lang, Msg::BtnHidePassword) } else { tr(lang, Msg::BtnShowPassword) })
            .clicked()
            {
                self.vault_show_password = !self.vault_show_password;
            }
            if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnGenerateRandomPassword)).small())
                .on_hover_text(tr(lang, Msg::BtnGenerateRandomPasswordTip))
                .clicked()
            {
                let pw = hyperzip_core::password::generate_strong_password(
                    &hyperzip_core::password::PasswordGenOptions::default(),
                );
                self.vault_new_password = pw.as_str().to_string();
                self.vault_show_password = true;
                self.vault_status = tr(lang, Msg::VaultRandomPasswordGenerated).to_string();
            }
            if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnGeneratePassphraseVault)).small())
                .on_hover_text(tr(lang, Msg::BtnGeneratePassphraseVaultTip))
                .clicked()
            {
                let pw = hyperzip_core::password::generate_strong_passphrase(
                    &hyperzip_core::password::PassphraseOptions {
                        words: 6,
                        separator: "-".to_string(),
                        include_number: true,
                        capitalize: false,
                    },
                );
                self.vault_new_password = pw.as_str().to_string();
                self.vault_show_password = true;
                self.vault_status = tr(lang, Msg::VaultPassphraseGenerated).to_string();
            }
            if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSave)).primary()).clicked()
                && !self.vault_new_label.trim().is_empty()
                && !self.vault_new_password.is_empty()
            {
                let label = self.vault_new_label.trim().to_string();
                let password = self.vault_new_password.clone();
                match PasswordVault::open_default() {
                    Ok(mut v) => match v.add(&label, &password) {
                        Ok(_) => {
                            self.vault_entries = v.list();
                            self.vault_new_label.clear();
                            self.vault_new_password.clear();
                            self.vault_status = tr(lang, Msg::VaultAdded).to_string();
                        }
                        Err(e) => {
                            self.vault_status = tr(lang, Msg::VaultSaveFailed).replace("{err}", &e.to_string());
                        }
                    },
                    Err(e) => {
                        self.vault_status = tr(lang, Msg::VaultOpenFailed).replace("{err}", &e.to_string());
                    }
                }
            }
        });
        if !self.vault_new_password.is_empty() {
            render_password_strength_bar(ui, &pal, &self.vault_new_password, lang);
        }
        if !self.vault_status.is_empty() {
            ui.label(RichText::new(&self.vault_status).small().color(pal.text_muted));
        }
        ui.add_space(8.0);
        let entries = self.vault_entries.clone();
        for item in entries {
            ui.horizontal(|ui| {
                let date = item.created_at.get(..10).unwrap_or(&item.created_at);
                ui.label(RichText::new(format!("[#{}] {} ({})", item.id, item.label, date)).color(pal.text));
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCopy)).small()).clicked() {
                    match PasswordVault::open_default()
                        .and_then(|v| v.get_password(item.id))
                    {
                        Ok(Some(pw)) => match clipboard_write_secret(pw.as_str()) {
                            Ok(()) => {
                                self.vault_status =
                                    tr(lang, Msg::VaultCopiedItem).replace("{label}", &item.label);
                            }
                            Err(e) => {
                                self.vault_status = tr(lang, Msg::VaultCopyFailed).replace("{err}", &e.to_string());
                            }
                        },
                        Ok(None) => {
                            self.vault_status = tr(lang, Msg::VaultEntryMissing).to_string();
                        }
                        Err(e) => {
                            self.vault_status = tr(lang, Msg::VaultReadFailed).replace("{err}", &e.to_string());
                        }
                    }
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnEdit)).small()).clicked() {
                    if self.vault_edit_id == Some(item.id) {
                        self.vault_edit_id = None;
                        self.vault_edit_password.clear();
                        self.vault_edit_show = false;
                    } else {
                        self.vault_edit_id = Some(item.id);
                        self.vault_edit_label = item.label.clone();
                        self.vault_edit_password.clear();
                        self.vault_edit_show = false;
                    }
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnDelete)).small()).clicked() {
                    if let Ok(mut v) = PasswordVault::open_default() {
                        let _ = v.remove(item.id);
                        self.vault_entries = v.list();
                        if self.vault_edit_id == Some(item.id) {
                            self.vault_edit_id = None;
                            self.vault_edit_password.clear();
                            self.vault_edit_show = false;
                        }
                        self.vault_status = tr(lang, Msg::VaultDeletedItem).replace("{label}", &item.label);
                    }
                }
            });

            if self.vault_edit_id == Some(item.id) {
                egui::Frame::NONE
                    .fill(pal.faint)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                    .corner_radius(egui::CornerRadius::same(pal.radius_lg))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, Msg::LabelNote));
                        ui.add(
                            theme::text_input(&mut self.vault_edit_label)
                                .hint_text(tr(lang, Msg::NoteHint))
                                .desired_width(180.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr(lang, Msg::LabelPassword));
                        ui.add(
                            theme::text_input(&mut self.vault_edit_password)
                                .password(!self.vault_edit_show)
                                .hint_text(tr(lang, Msg::EditPasswordHint))
                                .desired_width(200.0),
                        );
                        ui.toggle_value(&mut self.vault_edit_show, tr(lang, Msg::BtnShow))
                            .on_hover_text(if self.vault_edit_show { tr(lang, Msg::BtnHidePassword) } else { tr(lang, Msg::BtnShowPassword) });
                        let reveal_label =
                            if self.vault_edit_show && !self.vault_edit_password.is_empty() {
                                tr(lang, Msg::BtnHide)
                            } else {
                                tr(lang, Msg::BtnShowOriginal)
                            };
                        if theme::btn(ui, &pal, theme::Btn::new(reveal_label).small()).clicked() {
                            if self.vault_edit_show && !self.vault_edit_password.is_empty() {
                                self.vault_edit_show = false;
                            } else {
                                match PasswordVault::open_default()
                                    .and_then(|v| v.get_password(item.id))
                                {
                                    Ok(Some(pw)) => {
                                        self.vault_edit_password = pw.as_str().to_string();
                                        self.vault_edit_show = true;
                                    }
                                    Ok(None) => {
                                        self.vault_status = tr(lang, Msg::VaultEntryMissing).to_string();
                                    }
                                    Err(e) => {
                                        self.vault_status =
                                            tr(lang, Msg::VaultReadFailed).replace("{err}", &e.to_string());
                                    }
                                }
                            }
                        }
                    });
                    if !self.vault_edit_password.is_empty() {
                        render_password_strength_bar(ui, &pal, &self.vault_edit_password, lang);
                    }
                    ui.horizontal(|ui| {
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancelSmall)).small()).clicked() {
                            self.vault_edit_id = None;
                            self.vault_edit_password.clear();
                            self.vault_edit_show = false;
                        }
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSaveSmall)).small().primary()).clicked() {
                            let label = self.vault_edit_label.trim().to_string();
                            let label = if label.is_empty() {
                                item.label.clone()
                            } else {
                                label
                            };
                            let new_password = if self.vault_edit_password.is_empty() {
                                None
                            } else {
                                Some(self.vault_edit_password.clone())
                            };
                            match PasswordVault::open_default() {
                                Ok(mut v) => match v.update(
                                    item.id,
                                    &label,
                                    new_password.as_deref(),
                                ) {
                                    Ok(true) => {
                                        self.vault_entries = v.list();
                                        self.vault_edit_id = None;
                                        self.vault_edit_password.clear();
                                        self.vault_edit_show = false;
                                        self.vault_status =
                                            tr(lang, Msg::VaultUpdated).to_string();
                                    }
                                    Ok(false) => {
                                        self.vault_status = tr(lang, Msg::VaultEntryMissing).to_string();
                                    }
                                    Err(e) => {
                                        self.vault_status =
                                            tr(lang, Msg::VaultSaveFailed).replace("{err}", &e.to_string());
                                    }
                                },
                                Err(e) => {
                                    self.vault_status = tr(lang, Msg::VaultOpenFailed).replace("{err}", &e.to_string());
                                }
                            }
                        }
                    });
                });
            }
        }
    }

    fn render_settings_dialog(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut header_close = false;
        let modal_w = theme::modal_width(ctx, 720.0);
        theme::modal_shell(ctx, "hz_dialog_settings", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 32.0).max(280.0));
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::SettingsTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    header_close = true;
                }
                ui.add_space(8.0);
                // Segmented capsule tab bar — exactly 5 tabs, aligned with Standard.
                egui::Frame::NONE
                    .fill(pal.faint)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                    .corner_radius(egui::CornerRadius::same(pal.radius_lg))
                    .inner_margin(egui::Margin::same(4))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (tab, label) in [
                                (SettingsTab::General, tr(lang, Msg::TabGeneral)),
                                (SettingsTab::Appearance, tr(lang, Msg::TabAppearance)),
                                (SettingsTab::Security, tr(lang, Msg::TabSecurity)),
                                (SettingsTab::Vault, tr(lang, Msg::TabVault)),
                                (SettingsTab::About, tr(lang, Msg::TabAbout)),
                            ] {
                                if theme::pill(ui, &pal, label, self.settings_tab == tab).clicked()
                                    && self.settings_tab != tab
                                {
                                    self.settings_tab = tab;
                                    self.settings_scroll_reset = true;
                                }
                            }
                        });
                    });
                ui.add_space(6.0);

                let max_scroll_h = (ctx.screen_rect().height() * 0.8 - 170.0).clamp(160.0, 620.0);
                ui.style_mut().spacing.scroll = egui::style::ScrollStyle::thin();
                let mut scroll = egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(max_scroll_h);
                if self.settings_scroll_reset {
                    scroll = scroll.vertical_scroll_offset(0.0);
                    self.settings_scroll_reset = false;
                }
                scroll.show(ui, |ui| {
                        ui.set_width((ui.available_width() - 8.0).max(200.0));
                        match self.settings_tab {
                        SettingsTab::General => {
                            theme::settings_section_header(ui, &pal, tr(lang, Msg::SectionFontLang));
                            theme::settings_card(ui, &pal, |ui| {
                                let mut font_changed = false;
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::Sliders,
                                    tr(lang, Msg::LabelBaseFontSize),
                                    Some(tr(lang, Msg::BaseFontSizeHint)),
                                    |ui| {
                                        let mut size =
                                            self.config.ui_font_size.clamp(11.0, 18.0);
                                        if theme::fluent_slider(
                                            ui,
                                            &pal,
                                            &mut size,
                                            11.0..=18.0,
                                            0.5,
                                            200.0,
                                            " px",
                                            1,
                                        )
                                        .changed()
                                        {
                                            self.config.ui_font_size =
                                                (size.clamp(11.0, 18.0) * 2.0).round() / 2.0;
                                            font_changed = true;
                                        }
                                    },
                                );
                                if font_changed {
                                    self.apply_theme(ctx);
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                                let lang_opts = [
                                    (Language::ZhCn, "简体中文"),
                                    (Language::EnUs, "English"),
                                    (Language::JaJp, "日本語"),
                                ];
                                let mut new_lang: Option<Language> = None;
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::Globe,
                                    tr(lang, Msg::LabelLanguage),
                                    Some(tr(lang, Msg::LangSwitchHint)),
                                    |ui| {
                                        new_lang = theme::check_dropdown(
                                            ui,
                                            &pal,
                                            "settings_language",
                                            128.0,
                                            self.config.language,
                                            &lang_opts,
                                        );
                                    },
                                );
                                if let Some(l) = new_lang {
                                    self.config.language = l;
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                            });

                            theme::settings_section_header(
                                ui,
                                &pal,
                                tr(lang, Msg::LabelExtractBehavior),
                            );
                            theme::settings_card(ui, &pal, |ui| {
                                let preset_opts = [
                                    (hyperzip_core::types::CompressionPreset::Fast, tr(lang, Msg::PresetFastLabel)),
                                    (hyperzip_core::types::CompressionPreset::Balanced, tr(lang, Msg::PresetBalancedLabel)),
                                    (hyperzip_core::types::CompressionPreset::Ultra, tr(lang, Msg::PresetUltraLabel)),
                                ];
                                let mut new_preset: Option<hyperzip_core::types::CompressionPreset> = None;
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::File,
                                    tr(lang, Msg::LabelDefaultPreset),
                                    Some(tr(lang, Msg::DefaultPresetHint)),
                                    |ui| {
                                        new_preset = theme::check_dropdown(
                                            ui,
                                            &pal,
                                            "settings_default_preset",
                                            148.0,
                                            self.config.default_preset,
                                            &preset_opts,
                                        );
                                    },
                                );
                                if let Some(p) = new_preset {
                                    self.config.default_preset = p;
                                    let _ = self.config.save();
                                }
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::Folder,
                                    tr(lang, Msg::LabelSmartExtract),
                                    Some(tr(lang, Msg::SmartExtractHint)),
                                    |ui| {
                                        if ui
                                            .checkbox(
                                                &mut self.config.smart_extract_enabled,
                                                "",
                                            )
                                            .changed()
                                        {
                                            let _ = self.config.save();
                                        }
                                    },
                                );
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::ScopeArchive,
                                    tr(lang, Msg::LabelDeleteAfterExtract),
                                    None,
                                    |ui| {
                                        if ui
                                            .checkbox(
                                                &mut self.config.delete_archive_after_extract,
                                                "",
                                            )
                                            .changed()
                                        {
                                            let _ = self.config.save();
                                        }
                                    },
                                );
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::ScopeArchive,
                                    tr(lang, Msg::LabelAutoTryVault),
                                    Some(tr(lang, Msg::AutoTryVaultHint)),
                                    |ui| {
                                        if ui
                                            .checkbox(&mut self.config.auto_try_vault, "")
                                            .changed()
                                        {
                                            let _ = self.config.save();
                                        }
                                    },
                                );
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::ScopeArchive,
                                    tr(lang, Msg::LabelRecordRecent),
                                    None,
                                    |ui| {
                                        if ui
                                            .checkbox(
                                                &mut self.config.record_recent_archives,
                                                "",
                                            )
                                            .changed()
                                        {
                                            let _ = self.config.save();
                                        }
                                    },
                                );
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::ScopeArchive,
                                    tr(lang, Msg::HealthAutoCheck),
                                    Some(tr(lang, Msg::HealthAutoCheckTip)),
                                    |ui| {
                                        if ui
                                            .checkbox(
                                                &mut self.config.auto_health_check,
                                                "",
                                            )
                                            .changed()
                                        {
                                            let _ = self.config.save();
                                        }
                                    },
                                );
                                let conflict_opts = [
                                    (
                                        hyperzip_core::config::ExtractConflictPolicy::Ask,
                                        tr(lang, Msg::ConflictAsk),
                                    ),
                                    (
                                        hyperzip_core::config::ExtractConflictPolicy::Overwrite,
                                        tr(lang, Msg::ConflictOverwrite),
                                    ),
                                    (
                                        hyperzip_core::config::ExtractConflictPolicy::Skip,
                                        tr(lang, Msg::ConflictSkip),
                                    ),
                                    (
                                        hyperzip_core::config::ExtractConflictPolicy::AutoRename,
                                        tr(lang, Msg::ConflictAutoRename),
                                    ),
                                ];
                                let mut new_conflict: Option<
                                    hyperzip_core::config::ExtractConflictPolicy,
                                > = None;
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::File,
                                    tr(lang, Msg::LabelConflictPolicy),
                                    Some(tr(lang, Msg::ConflictPolicyHint)),
                                    |ui| {
                                        new_conflict = theme::check_dropdown(
                                            ui,
                                            &pal,
                                            "settings_conflict_policy",
                                            148.0,
                                            self.config.extract_conflict_policy,
                                            &conflict_opts,
                                        );
                                    },
                                );
                                if let Some(p) = new_conflict {
                                    self.config.extract_conflict_policy = p;
                                    let _ = self.config.save();
                                }
                            });

                            theme::settings_section_header(
                                ui,
                                &pal,
                                tr(lang, Msg::LabelShellIntegration),
                            );
                            theme::settings_card(ui, &pal, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                        if theme::btn(
                                            ui,
                                            &pal,
                                            theme::Btn::new(tr(lang, Msg::BtnRegisterShell)),
                                        )
                                        .clicked()
                                        {
                                            match self.register_shell_menu(true) {
                                                Ok(()) => {
                                                    self.status_message = tr(lang, Msg::ShellRegistered)
                                                        .to_string();
                                                    self.status_is_error = false;
                                                }
                                                Err(e) => {
                                                    self.status_message =
                                                        tr(lang, Msg::ShellRegisterFailed).replace("{err}", &e);
                                                    self.status_is_error = true;
                                                }
                                            }
                                        }
                                        if theme::btn(
                                            ui,
                                            &pal,
                                            theme::Btn::new(tr(lang, Msg::BtnUnregisterShell)),
                                        )
                                        .clicked()
                                        {
                                            match hyperzip_win::shell_reg::unregister_shell_integration()
                                            {
                                                Ok(()) => {
                                                    self.status_message =
                                                        tr(lang, Msg::ShellUnregistered).to_string();
                                                    self.status_is_error = false;
                                                }
                                                Err(e) => {
                                                    self.status_message =
                                                        tr(lang, Msg::ShellUnregisterFailed).replace("{err}", &e.to_string());
                                                    self.status_is_error = true;
                                                }
                                            }
                                        }
                                    });

                                // Phase 3.9: built-in shell menu items list
                                // (parity with Standard: enable / reorder / group / preview / save & apply)
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(tr(lang, Msg::BuiltinShellItems))
                                            .strong()
                                            .size(13.0)
                                            .color(pal.text),
                                    );
                                    ui.add_space(2.0);
                                    // Ensure every built-in verb has an override entry in config.
                                    for (verb, _label, _cmd, _files_only) in
                                        hyperzip_win::shell_reg::BUILTIN_DEFS
                                    {
                                        let verb = *verb;
                                        if !self
                                            .config
                                            .shell_builtin_overrides
                                            .iter()
                                            .any(|o| o.verb == verb)
                                        {
                                            self.config.shell_builtin_overrides.push(
                                                hyperzip_core::config::BuiltinShellItemOverride {
                                                    verb: verb.to_string(),
                                                    enabled: true,
                                                    order: 0,
                                                    submenu: String::new(),
                                                },
                                            );
                                        }
                                    }

                                    // Localized label per built-in verb (matches the Standard UI).
                                    let verb_label = |v: &str| -> &'static str {
                                        match v {
                                            "01_smart_extract" => tr(lang, Msg::ShellVerbSmartExtract),
                                            "03_extract_to" => tr(lang, Msg::ShellVerbExtractTo),
                                            "04_add_zip" => tr(lang, Msg::ShellVerbAddZip),
                                            "05_add_7z" => tr(lang, Msg::ShellVerbAdd7z),
                                            "06_add_custom" => tr(lang, Msg::ShellVerbAddCustom),
                                            "07_hash" => tr(lang, Msg::ShellVerbHash),
                                            "08_open_gui" => tr(lang, Msg::ShellVerbOpenGui),
                                            _ => "",
                                        }
                                    };

                                    // Effective visual order (override.order, 0 = default index).
                                    let mut order_list: Vec<(usize, u32, String)> =
                                        hyperzip_win::shell_reg::BUILTIN_DEFS
                                            .iter()
                                            .enumerate()
                                            .map(|(i, (verb, ..))| {
                                                let ord = self
                                                    .config
                                                    .shell_builtin_overrides
                                                    .iter()
                                                    .find(|o| o.verb == *verb)
                                                    .map(|o| o.order)
                                                    .unwrap_or(0);
                                                (
                                                    i,
                                                    if ord == 0 { i as u32 + 1 } else { ord },
                                                    verb.to_string(),
                                                )
                                            })
                                            .collect();
                                    order_list.sort_by_key(|&(_, ord, _)| ord);

                                    // Distinct submenu group names across built-ins.
                                    let mut groups: Vec<String> = self
                                        .config
                                        .shell_builtin_overrides
                                        .iter()
                                        .map(|o| o.submenu.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    groups.sort();
                                    groups.dedup();

                                    const GROUP_NEW: usize = usize::MAX;
                                    let mut reorder: Option<(usize, isize)> = None;

                                    for (vis, (_, _ord, verb)) in order_list.iter().enumerate() {
                                        let verb = verb.clone();
                                        let (mut enabled, cur) = {
                                            let ov = self
                                                .config
                                                .shell_builtin_overrides
                                                .iter()
                                                .find(|o| o.verb == verb);
                                            (
                                                ov.map(|o| o.enabled).unwrap_or(true),
                                                ov.map(|o| o.submenu.trim().to_string())
                                                    .unwrap_or_default(),
                                            )
                                        };

                                        // Group picker options: 顶层 / groups / stale / 新建分组…
                                        let mut opts: Vec<(usize, String)> =
                                            vec![(0, tr(lang, Msg::ShellGroupTop).to_string())];
                                        for (gi, g) in groups.iter().enumerate() {
                                            let count = self
                                                .config
                                                .shell_builtin_overrides
                                                .iter()
                                                .filter(|o| o.submenu.trim() == *g)
                                                .count();
                                            opts.push((
                                                gi + 1,
                                                format!(
                                                    "{}「{}」 · {} {}",
                                                    tr(lang, Msg::ShellGroupIn),
                                                    g,
                                                    count,
                                                    tr(lang, Msg::ShellGroupItems)
                                                ),
                                            ));
                                        }
                                        let mut sel: usize = 0;
                                        if !cur.is_empty() {
                                            if let Some(gi) = groups.iter().position(|g| *g == cur) {
                                                sel = gi + 1;
                                            } else {
                                                sel = groups.len() + 1;
                                                opts.push((
                                                    sel,
                                                    format!(
                                                        "{}「{}」 · 0 {}",
                                                        tr(lang, Msg::ShellGroupIn),
                                                        cur,
                                                        tr(lang, Msg::ShellGroupItems)
                                                    ),
                                                ));
                                            }
                                        }
                                        opts.push((
                                            GROUP_NEW,
                                            tr(lang, Msg::ShellGroupNew).to_string(),
                                        ));
                                        let opt_refs: Vec<(usize, &str)> =
                                            opts.iter().map(|(i, s)| (*i, s.as_str())).collect();

                                        ui.horizontal(|ui| {
                                            if theme::btn(
                                                ui,
                                                &pal,
                                                theme::Btn::new("↑").small().enabled(vis > 0),
                                            )
                                            .on_hover_text(tr(lang, Msg::ShellMoveUp))
                                            .clicked()
                                            {
                                                if reorder.is_none() {
                                                    reorder = Some((vis, -1));
                                                }
                                            }
                                            if theme::btn(
                                                ui,
                                                &pal,
                                                theme::Btn::new("↓")
                                                    .small()
                                                    .enabled(vis + 1 < order_list.len()),
                                            )
                                            .on_hover_text(tr(lang, Msg::ShellMoveDown))
                                            .clicked()
                                            {
                                                if reorder.is_none() {
                                                    reorder = Some((vis, 1));
                                                }
                                            }
                                            ui.checkbox(&mut enabled, verb_label(&verb));
                                            if enabled
                                                != self
                                                    .config
                                                    .shell_builtin_overrides
                                                    .iter()
                                                    .find(|o| o.verb == verb)
                                                    .map(|o| o.enabled)
                                                    .unwrap_or(true)
                                            {
                                                if let Some(o) = self
                                                    .config
                                                    .shell_builtin_overrides
                                                    .iter_mut()
                                                    .find(|o| o.verb == verb)
                                                {
                                                    o.enabled = enabled;
                                                }
                                            }
                                            if let Some(new_sel) = theme::check_dropdown(
                                                ui,
                                                &pal,
                                                ("shell_group_sel", verb.as_str()),
                                                170.0,
                                                sel,
                                                &opt_refs,
                                            ) {
                                                if new_sel == GROUP_NEW {
                                                    self.shell_new_group_for = Some(verb.clone());
                                                    self.prompt_modal = Some(PromptState {
                                                        title: tr(lang, Msg::ShellGroupPrompt).to_string(),
                                                        label: tr(lang, Msg::ShellGroupPromptLabel).to_string(),
                                                        value: cur.clone(),
                                                        action: PromptAction::NewShellGroup(verb.clone()),
                                                    });
                                                } else if new_sel != sel {
                                                    let new_sub = if new_sel == 0 {
                                                        String::new()
                                                    } else if new_sel <= groups.len() {
                                                        groups[new_sel - 1].clone()
                                                    } else {
                                                        cur.clone()
                                                    };
                                                    if let Some(o) = self
                                                        .config
                                                        .shell_builtin_overrides
                                                        .iter_mut()
                                                        .find(|o| o.verb == verb)
                                                    {
                                                        o.submenu = new_sub;
                                                    }
                                                }
                                            }
                                        });
                                    }

                                    // Apply pending ↑ / ↓ reorder (swap + reassign explicit orders).
                                    if let Some((from, delta)) = reorder {
                                        let to = from as isize + delta;
                                        if to >= 0 && (to as usize) < order_list.len() {
                                            order_list.swap(from, to as usize);
                                            for (i, (_, ord, _)) in order_list.iter_mut().enumerate() {
                                                *ord = i as u32 + 1;
                                            }
                                            for (_, ord, v) in &order_list {
                                                if let Some(o) = self
                                                    .config
                                                    .shell_builtin_overrides
                                                    .iter_mut()
                                                    .find(|o| o.verb == *v)
                                                {
                                                    o.order = *ord;
                                                }
                                            }
                                        }
                                    }

                                    // Live preview of the resulting context menu (top level + groups).
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(tr(lang, Msg::ShellPreviewTitle))
                                            .weak()
                                            .size(12.0)
                                            .color(pal.text_muted),
                                    );
                                    ui.add_space(2.0);
                                    let mut preview_rows = 0usize;
                                    for (_, _, v) in &order_list {
                                        let ov = self
                                            .config
                                            .shell_builtin_overrides
                                            .iter()
                                            .find(|o| o.verb == *v);
                                        let Some(ov) = ov else { continue };
                                        if !ov.enabled || !ov.submenu.trim().is_empty() {
                                            continue;
                                        }
                                        ui.label(
                                            RichText::new(format!("▤  {}", verb_label(v)))
                                                .size(12.5)
                                                .color(pal.text),
                                        );
                                        preview_rows += 1;
                                    }
                                    for g in &groups {
                                        let members: Vec<&str> = order_list
                                            .iter()
                                            .filter(|(_, _, v)| {
                                                self.config
                                                    .shell_builtin_overrides
                                                    .iter()
                                                    .find(|o| o.verb == *v)
                                                    .map(|o| o.enabled && o.submenu.trim() == *g)
                                                    .unwrap_or(false)
                                            })
                                            .map(|(_, _, v)| v.as_str())
                                            .collect();
                                        if members.is_empty() {
                                            continue;
                                        }
                                        ui.label(
                                            RichText::new(format!("📁  {}", g))
                                                .size(12.5)
                                                .color(pal.accent),
                                        );
                                        for m in members {
                                            ui.label(
                                                RichText::new(format!("      ▤  {}", verb_label(m)))
                                                    .size(12.0)
                                                    .color(pal.text_muted),
                                            );
                                            preview_rows += 1;
                                        }
                                        preview_rows += 1;
                                    }
                                    if preview_rows == 0 {
                                        ui.label(
                                            RichText::new(tr(lang, Msg::ShellPreviewEmpty))
                                                .size(12.0)
                                                .color(pal.text_muted),
                                        );
                                    }

                                    ui.add_space(4.0);
                                    let shell_dirty = self.config.shell_builtin_overrides
                                        != self.shell_overrides_snapshot;
                                    if shell_dirty {
                                        ui.label(
                                            RichText::new(tr(lang, Msg::ShellUnsavedHint))
                                                .size(12.0)
                                                .color(pal.warn),
                                        );
                                    }
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::BtnSaveAndApply))
                                            .enabled(shell_dirty)
                                            .primary(),
                                    )
                                    .on_hover_text(tr(lang, Msg::SaveShellTip))
                                    .clicked()
                                    {
                                        let _ = self.config.save();
                                        match self.refresh_shell_menu() {
                                            Ok(()) => {
                                                self.status_message =
                                                    tr(lang, Msg::ShellSavedApplied).to_string();
                                                self.status_is_error = false;
                                                // 与标准版一致：保存并应用后弹出反馈框。
                                                self.feedback_modal = Some(FeedbackState {
                                                    title: tr(lang, Msg::ShellSavedApplied).to_string(),
                                                    message: tr(lang, Msg::ShellSavedApplied).to_string(),
                                                    is_error: false,
                                                });
                                            }
                                            Err(e) => {
                                                self.status_message = tr(lang, Msg::ShellRegisterFailed)
                                                    .replace("{err}", &e);
                                                self.status_is_error = true;
                                                self.feedback_modal = Some(FeedbackState {
                                                    title: tr(lang, Msg::ShellSavedApplied).to_string(),
                                                    message: tr(lang, Msg::ShellRegisterFailed)
                                                        .replace("{err}", &e),
                                                    is_error: true,
                                                });
                                            }
                                        }
                                        self.shell_overrides_snapshot =
                                            self.config.shell_builtin_overrides.clone();
                                    }
                            });
                        }

                        SettingsTab::Appearance => {
                            let dark_now = self.is_dark();

                            theme::settings_card(ui, &pal, |ui| {
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::ThemeContrast,
                                    tr(lang, Msg::LabelThemeMode),
                                    Some(tr(lang, Msg::ThemeModeHint)),
                                    |_ui| {},
                                );
                                ui.add_space(4.0);
                                let prev_theme = self.config.theme;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if theme::theme_mode_card(
                                        ui,
                                        &pal,
                                        tr(lang, Msg::ThemeLight),
                                        theme::ModePreview::Light,
                                        self.config.theme == ThemeMode::Light,
                                    )
                                    .clicked()
                                    {
                                        self.config.theme = ThemeMode::Light;
                                    }
                                    if theme::theme_mode_card(
                                        ui,
                                        &pal,
                                        tr(lang, Msg::ThemeDark),
                                        theme::ModePreview::Dark,
                                        self.config.theme == ThemeMode::Dark,
                                    )
                                    .clicked()
                                    {
                                        self.config.theme = ThemeMode::Dark;
                                    }
                                    if theme::theme_mode_card(
                                        ui,
                                        &pal,
                                        tr(lang, Msg::ThemeSystem),
                                        theme::ModePreview::System,
                                        self.config.theme == ThemeMode::System,
                                    )
                                    .clicked()
                                    {
                                        self.config.theme = ThemeMode::System;
                                    }
                                });
                                if self.config.theme != prev_theme {
                                    self.config.color_mode = match self.config.theme {
                                        ThemeMode::System => "auto",
                                        ThemeMode::Dark => "dark",
                                        ThemeMode::Light => "light",
                                    }
                                    .to_string();
                                    self.apply_theme(ctx);
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                            });

                            ui.add_space(10.0);

                            // 强调色
                            theme::settings_card(ui, &pal, |ui| {
                                let mut accent_changed = false;
                                let cur_seed = theme::resolve_seed(&self.config, dark_now);
                                let cur_hex = format!(
                                    "#{:02x}{:02x}{:02x}",
                                    cur_seed.0, cur_seed.1, cur_seed.2
                                );
                                let cur_name = ACCENT_CHOICES
                                    .iter()
                                    .find(|(_, hex)| {
                                        theme::parse_hex_color(hex)
                                            .map(|c| {
                                                (c.r(), c.g(), c.b())
                                                    == (cur_seed.0, cur_seed.1, cur_seed.2)
                                            })
                                            .unwrap_or(false)
                                    })
                                    .map(|(name, _)| *name);
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::Droplet,
                                    tr(lang, Msg::LabelAccent),
                                    Some(tr(lang, Msg::AccentHint)),
                                    |ui| {
                                        let using_system_accent = self
                                            .config
                                            .theme_accent
                                            .trim()
                                            .is_empty()
                                            && self.config.theme_sync_system_accent
                                            && hyperzip_win::theme::system_accent_color()
                                                .is_some();
                                        let display = match cur_name {
                                            Some(name) => format!("{name} {cur_hex}"),
                                            None if using_system_accent => {
                                                tr(lang, Msg::AccentFollowSystem).replace("{hex}", &cur_hex)
                                            }
                                            None => cur_hex.clone(),
                                        };
                                        egui::Frame::NONE
                                            .fill(pal.faint)
                                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                                            .corner_radius(egui::CornerRadius::same(
                                                pal.radius_sm,
                                            ))
                                            .inner_margin(egui::Margin::symmetric(8, 3))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(display)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(pal.text_muted),
                                                );
                                            });
                                    },
                                );
                                ui.add_space(4.0);
                                let mut picked_accent: Option<&'static str> = None;
                                let mut toggle_custom = false;
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    for (name, hex) in ACCENT_CHOICES {
                                        let col = theme::parse_hex_color(hex)
                                            .unwrap_or(pal.text_muted);
                                        let is_selected = !self.settings_custom_open
                                            && theme::parse_hex_color(hex)
                                                .map(|c| {
                                                    (c.r(), c.g(), c.b())
                                                        == (cur_seed.0, cur_seed.1, cur_seed.2)
                                                })
                                                .unwrap_or(false);
                                        if theme::accent_swatch(ui, col, is_selected, name)
                                            .clicked()
                                        {
                                            picked_accent = Some(hex);
                                        }
                                    }
                                    if custom_accent_swatch(
                                        ui,
                                        self.settings_custom_open || cur_name.is_none(),
                                        tr(lang, Msg::AccentCustom),
                                    )
                                    .clicked()
                                    {
                                        toggle_custom = true;
                                    }
                                });
                                if let Some(hex) = picked_accent {
                                    self.config.theme_accent = hex.to_string();
                                    self.config.theme_sync_system_accent = false;
                                    self.settings_hex_input = hex.to_string();
                                    self.settings_custom_open = false;
                                    accent_changed = true;
                                }
                                if toggle_custom {
                                    self.settings_custom_open = !self.settings_custom_open;
                                    if self.settings_custom_open {
                                        self.settings_hex_input = cur_hex.clone();
                                    }
                                }

                                ui.add_space(8.0);
                                let mut follow = self.config.theme_sync_system_accent;
                                if ui
                                    .checkbox(&mut follow, tr(lang, Msg::AccentSyncWindows))
                                    .on_hover_text(tr(lang, Msg::AccentSyncWindowsTip))
                                    .changed()
                                {
                                    let before_hex = theme::color_to_hex(theme::accent(
                                        &self.config,
                                        dark_now,
                                    ));
                                    self.config.theme_sync_system_accent = follow;
                                    if follow {
                                        self.config.theme_accent.clear();
                                        let seed =
                                            theme::resolve_seed(&self.config, dark_now);
                                        self.settings_hex_input = format!(
                                            "#{:02x}{:02x}{:02x}",
                                            seed.0, seed.1, seed.2
                                        );
                                    } else {
                                        self.config.theme_accent = before_hex.clone();
                                        self.settings_hex_input = before_hex;
                                    }
                                    accent_changed = true;
                                }
                                ui.label(
                                    RichText::new(tr(lang, Msg::AccentLiveHint))
                                        .size(11.0)
                                        .color(pal.text_subtle),
                                );

                                if self.settings_custom_open {
                                    ui.add_space(8.0);
                                    let start = cur_seed;
                                    let mut new_rgb: Option<[u8; 3]> = None;
                                    let mut hex_invalid = false;
                                    egui::Frame::NONE
                                        .fill(pal.faint)
                                        .stroke(egui::Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(egui::CornerRadius::same(pal.radius_lg))
                                        .inner_margin(egui::Margin::symmetric(14, 12))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 8.0;
                                                let (irect, _) = ui.allocate_exact_size(
                                                    egui::vec2(16.0, 20.0),
                                                    egui::Sense::hover(),
                                                );
                                                let icon_rect = egui::Rect::from_center_size(
                                                    irect.center(),
                                                    egui::vec2(16.0, 16.0),
                                                );
                                                theme::paint_icon(
                                                    ui.painter(),
                                                    icon_rect,
                                                    theme::Icon::Palette,
                                                    pal.accent,
                                                );
                                                ui.label(
                                                    RichText::new(tr(lang, Msg::AccentCustomTitle))
                                                        .strong()
                                                        .size(13.0)
                                                        .color(pal.text),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if theme::btn(
                                                            ui,
                                                            &pal,
                                                            theme::Btn::new(tr(lang, Msg::BtnResetDefaultsSmall)).small(),
                                                        )
                                                        .clicked()
                                                        {
                                                            self.config.theme_accent.clear();
                                                            self.config.theme_sync_system_accent =
                                                                true;
                                                            let seed = theme::resolve_seed(
                                                                &self.config,
                                                                dark_now,
                                                            );
                                                            self.settings_hex_input = format!(
                                                                "#{:02x}{:02x}{:02x}",
                                                                seed.0, seed.1, seed.2
                                                            );
                                                            accent_changed = true;
                                                        }
                                                    },
                                                );
                                            });
                                            ui.add_space(8.0);
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(tr(lang, Msg::LabelPickColor))
                                                        .size(12.0)
                                                        .color(pal.text_muted),
                                                );
                                                let mut rgb = [start.0, start.1, start.2];
                                                if ui.color_edit_button_srgb(&mut rgb).changed() {
                                                    new_rgb = Some(rgb);
                                                }
                                                ui.add_space(8.0);
                                                ui.label(
                                                    RichText::new(tr(lang, Msg::LabelHexColor))
                                                        .size(12.0)
                                                        .color(pal.text_muted),
                                                );
                                                let hex_resp = ui.add(
                                                    theme::text_input(
                                                        &mut self.settings_hex_input,
                                                    )
                                                    .desired_width(92.0)
                                                    .hint_text("#RRGGBB"),
                                                );
                                                if hex_resp.changed() {
                                                    let raw = self
                                                        .settings_hex_input
                                                        .trim()
                                                        .to_string();
                                                    if let Some(c) =
                                                        theme::parse_hex_color(&raw)
                                                    {
                                                        let nr = [c.r(), c.g(), c.b()];
                                                        if nr
                                                            != [start.0, start.1, start.2]
                                                        {
                                                            new_rgb = Some(nr);
                                                        }
                                                    } else {
                                                        hex_invalid = true;
                                                    }
                                                }
                                            });
                                            if hex_invalid
                                                && !self.settings_hex_input.trim().is_empty()
                                            {
                                                ui.label(
                                                    RichText::new(
                                                        tr(lang, Msg::HexFormatInvalid),
                                                    )
                                                    .size(11.0)
                                                    .color(pal.danger),
                                                );
                                            }
                                            if let Some(nr) = new_rgb {
                                                let hex = format!(
                                                    "#{:02x}{:02x}{:02x}",
                                                    nr[0], nr[1], nr[2]
                                                );
                                                self.config.theme_accent = hex.clone();
                                                self.config.theme_sync_system_accent = false;
                                                self.settings_hex_input = hex;
                                                accent_changed = true;
                                            }
                                        });
                                }

                                if accent_changed {
                                    self.apply_theme(ctx);
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                            });

                            ui.add_space(10.0);

                            // 背景质感
                            theme::settings_card(ui, &pal, |ui| {
                                let mat_opts = [
                                    (MaterialChoice::Acrylic, tr(lang, Msg::MaterialAcrylic)),
                                    (MaterialChoice::Mica, tr(lang, Msg::MaterialMica)),
                                    (MaterialChoice::MicaAlt, tr(lang, Msg::MaterialMicaAlt)),
                                    (MaterialChoice::None, tr(lang, Msg::MaterialNone)),
                                ];
                                let cur_mat = MaterialChoice::from_config(&self.config);
                                let mut mat_changed: Option<MaterialChoice> = None;
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::WindowBackdrop,
                                    tr(lang, Msg::LabelMaterial),
                                    Some(tr(lang, Msg::MaterialHint)),
                                    |ui| {
                                        if let Some(m) = theme::check_dropdown(
                                            ui,
                                            &pal,
                                            "settings_material",
                                            168.0,
                                            cur_mat,
                                            &mat_opts,
                                        ) {
                                            mat_changed = Some(m);
                                        }
                                    },
                                );
                                if let Some(m) = mat_changed {
                                    self.config.theme_material =
                                        m.config_value().to_string();
                                    self.applied_material = None;
                                    self.apply_theme(ctx);
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                            });

                            ui.add_space(10.0);

                            // 背景色调
                            theme::settings_card(ui, &pal, |ui| {
                                let tint_opts = [
                                    (TintChoice::Default, tr(lang, Msg::TintDefault)),
                                    (TintChoice::Accent, tr(lang, Msg::TintAccent)),
                                    (TintChoice::DeepBlue, tr(lang, Msg::TintDeepBlue)),
                                    (TintChoice::Frost, tr(lang, Msg::TintFrost)),
                                    (TintChoice::WarmPaper, tr(lang, Msg::TintWarmPaper)),
                                ];
                                let cur_tint = TintChoice::from_config(&self.config);
                                let mut tint_changed: Option<TintChoice> = None;
                                theme::settings_row(
                                    ui,
                                    &pal,
                                    theme::Icon::Palette,
                                    tr(lang, Msg::LabelTint),
                                    Some(tr(lang, Msg::TintHint)),
                                    |ui| {
                                        if let Some(t) = theme::check_dropdown(
                                            ui,
                                            &pal,
                                            "settings_tint",
                                            168.0,
                                            cur_tint,
                                            &tint_opts,
                                        ) {
                                            tint_changed = Some(t);
                                        }
                                    },
                                );
                                if let Some(t) = tint_changed {
                                    self.config.theme_tint = t.config_value().to_string();
                                    self.apply_theme(ctx);
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                            });

                            ui.add_space(10.0);

                            // 外观微调
                            theme::settings_card(ui, &pal, |ui| {
                                ui.horizontal(|ui| {
                                    theme::settings_row(
                                        ui,
                                        &pal,
                                        theme::Icon::Sliders,
                                        tr(lang, Msg::LabelTweak),
                                        Some(tr(lang, Msg::TweakHint)),
                                        |_ui| {},
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        // Phase 3.8: 重置默认 button
                                        if theme::btn(
                                            ui,
                                            &pal,
                                            theme::Btn::new(tr(lang, Msg::BtnResetAppearance)).small(),
                                        )
                                        .on_hover_text(tr(lang, Msg::TweakResetTip))
                                        .clicked()
                                        {
                                            // 与 HyperConfig::default() 保持一致，
                                            // 避免重置后与首次启动的出厂外观出现差异。
                                            let defaults =
                                                hyperzip_core::config::HyperConfig::default();
                                            self.config.theme_opacity = defaults.theme_opacity;
                                            self.config.theme_radius = defaults.theme_radius;
                                            self.config.theme_row_height = defaults.theme_row_height;
                                            self.config.ui_scale = defaults.ui_scale;
                                            ctx.set_zoom_factor(1.0);
                                            self.pending_scale_confirm = None;
                                            self.apply_theme(ctx);
                                            let _ = self.config.save();
                                            ctx.request_repaint();
                                        }
                                    });
                                });
                                ui.add_space(4.0);
                                let mut appearance_changed = false;
                                egui::Grid::new("lite_appearance_sliders")
                                    .num_columns(2)
                                    .spacing([12.0, 8.0])
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(tr(lang, Msg::LabelOpacity))
                                                .size(12.5)
                                                .color(pal.text_muted),
                                        );
                                        let mut opacity_pct = (self
                                            .config
                                            .theme_opacity
                                            .clamp(0.25, 1.0)
                                            * 100.0)
                                            .round();
                                        if theme::fluent_slider(
                                            ui,
                                            &pal,
                                            &mut opacity_pct,
                                            25.0..=100.0,
                                            1.0,
                                            200.0,
                                            "%",
                                            0,
                                        )
                                        .changed()
                                        {
                                            self.config.theme_opacity =
                                                opacity_pct / 100.0;
                                            appearance_changed = true;
                                        }
                                        ui.end_row();

                                        ui.label(
                                            RichText::new(tr(lang, Msg::LabelCornerRadius))
                                                .size(12.5)
                                                .color(pal.text_muted),
                                        );
                                        let mut radius_px = self.config.theme_radius as f32;
                                        if theme::fluent_slider(
                                            ui,
                                            &pal,
                                            &mut radius_px,
                                            0.0..=24.0,
                                            1.0,
                                            200.0,
                                            " px",
                                            0,
                                        )
                                        .changed()
                                        {
                                            self.config.theme_radius = radius_px as u8;
                                            appearance_changed = true;
                                        }
                                        ui.end_row();

                                        ui.label(
                                            RichText::new(tr(lang, Msg::LabelRowHeight))
                                                .size(12.5)
                                                .color(pal.text_muted),
                                        );
                                        let mut row_h = self.config.theme_row_height as f32;
                                        if theme::fluent_slider(
                                            ui,
                                            &pal,
                                            &mut row_h,
                                            22.0..=44.0,
                                            1.0,
                                            200.0,
                                            " px",
                                            0,
                                        )
                                        .changed()
                                        {
                                            self.config.theme_row_height = row_h as u8;
                                            appearance_changed = true;
                                        }
                                        ui.end_row();

                                        ui.label(
                                            RichText::new(tr(lang, Msg::LabelUiScale))
                                                .size(12.5)
                                                .color(pal.text_muted),
                                        );
                                        // 固定缩放挡位下拉：避免连续拖动滑块时界面实时变化导致设置面板无法操作
                                        const SCALE_LEVELS: [(f32, &str); 7] = [
                                            (0.75, "75%"),
                                            (0.90, "90%"),
                                            (1.00, "100%"),
                                            (1.10, "110%"),
                                            (1.25, "125%"),
                                            (1.50, "150%"),
                                            (1.75, "175%"),
                                        ];
                                        let cur_scale =
                                            self.config.ui_scale.clamp(0.75, 1.75);
                                        let cur_level = SCALE_LEVELS
                                            .iter()
                                            .min_by(|a, b| {
                                                (a.0 - cur_scale)
                                                    .abs()
                                                    .total_cmp(&(b.0 - cur_scale).abs())
                                            })
                                            .map(|(v, _)| *v)
                                            .unwrap_or(1.0);
                                        if let Some(t) = theme::check_dropdown(
                                            ui,
                                            &pal,
                                            "settings_ui_scale",
                                            168.0,
                                            cur_level,
                                            &SCALE_LEVELS,
                                        ) {
                                            if (t - cur_scale).abs() > 0.005 {
                                                self.config.ui_scale = t;
                                                ctx.set_zoom_factor(t);
                                                self.pending_scale_confirm =
                                                    Some(PendingScaleConfirm {
                                                        applied: t,
                                                        previous: cur_scale,
                                                        deadline: Instant::now()
                                                            + std::time::Duration::from_secs(
                                                                10,
                                                            ),
                                                    });
                                                ctx.request_repaint();
                                            }
                                        }
                                        ui.end_row();

                                        ui.label("");
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(
                                                    tr(lang, Msg::ScaleShortcutHint),
                                                )
                                                .size(11.0)
                                                .color(pal.text_subtle),
                                            );
                                            if theme::btn(
                                                ui,
                                                &pal,
                                                theme::Btn::new(tr(lang, Msg::BtnReset100)).small(),
                                            )
                                            .clicked()
                                            {
                                                self.config.ui_scale = 1.0;
                                                ctx.set_zoom_factor(1.0);
                                                self.pending_scale_confirm = None;
                                                appearance_changed = true;
                                            }
                                        });
                                        ui.end_row();
                                    });
                                if appearance_changed {
                                    self.apply_theme(ctx);
                                    let _ = self.config.save();
                                    ctx.request_repaint();
                                }
                            });
                        }

                        SettingsTab::Security => {
                            theme::settings_section_header(
                                ui,
                                &pal,
                                tr(lang, Msg::LabelSecurityShield),
                            );
                            theme::settings_card(ui, &pal, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::LabelZipBombRatio))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    let mut ratio =
                                        self.config.security.max_compression_ratio as f32;
                                    if theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut ratio,
                                        20.0..=500.0,
                                        10.0,
                                        200.0,
                                        "x",
                                        0,
                                    )
                                    .changed()
                                    {
                                        self.config.security.max_compression_ratio =
                                            ratio as f64;
                                        let _ = self.config.save();
                                    }
                                });
                                ui.add_space(4.0);
                                // Phase 3.4: missing threshold fields
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::LabelMinFileSize))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    let mut min_mb =
                                        (self.config.security.ratio_check_min_bytes
                                            / (1024 * 1024))
                                            as f32;
                                    if theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut min_mb,
                                        1.0..=256.0,
                                        1.0,
                                        200.0,
                                        " MiB",
                                        0,
                                    )
                                    .changed()
                                    {
                                        self.config.security.ratio_check_min_bytes =
                                            (min_mb.round() as u64) * 1024 * 1024;
                                        let _ = self.config.save();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::LabelMaxTotalExtract))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    let mut total_gib =
                                        (self.config.security.max_total_extracted_bytes
                                            / (1024 * 1024 * 1024))
                                            as f32;
                                    if theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut total_gib,
                                        1.0..=500.0,
                                        1.0,
                                        200.0,
                                        " GiB",
                                        0,
                                    )
                                    .changed()
                                    {
                                        self.config.security.max_total_extracted_bytes =
                                            (total_gib.round() as u64) * 1024 * 1024 * 1024;
                                        let _ = self.config.save();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::LabelMaxSingleFile))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    let mut file_gib =
                                        (self.config.security.max_single_file_bytes
                                            / (1024 * 1024 * 1024))
                                            as f32;
                                    if theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut file_gib,
                                        1.0..=200.0,
                                        1.0,
                                        200.0,
                                        " GiB",
                                        0,
                                    )
                                    .changed()
                                    {
                                        self.config.security.max_single_file_bytes =
                                            (file_gib.round() as u64) * 1024 * 1024 * 1024;
                                        let _ = self.config.save();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::LabelMaxEntries))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    let mut entries_k =
                                        (self.config.security.max_entry_count as f32) / 1000.0;
                                    if theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut entries_k,
                                        10.0..=10000.0,
                                        10.0,
                                        200.0,
                                        "k",
                                        0,
                                    )
                                    .changed()
                                    {
                                        self.config.security.max_entry_count =
                                            (entries_k.round() as usize) * 1000;
                                        let _ = self.config.save();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tr(lang, Msg::LabelMaxNesting))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                    );
                                    let mut depth =
                                        self.config.security.max_nesting_depth as f32;
                                    if theme::fluent_slider(
                                        ui,
                                        &pal,
                                        &mut depth,
                                        8.0..=256.0,
                                        1.0,
                                        200.0,
                                        tr(lang, Msg::NestingSuffix),
                                        0,
                                    )
                                    .changed()
                                    {
                                        self.config.security.max_nesting_depth =
                                            depth.round() as usize;
                                        let _ = self.config.save();
                                    }
                                });
                                ui.add_space(4.0);
                                ui.checkbox(
                                    &mut self.config.security.block_symlink_escape,
                                    tr(lang, Msg::CheckboxBlockSymlink),
                                );
                                ui.checkbox(
                                    &mut self.config.security.block_ntfs_ads,
                                    tr(lang, Msg::CheckboxBlockAds),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(tr(lang, Msg::LabelInboundShield))
                                        .strong()
                                        .size(13.0)
                                        .color(pal.text),
                                );
                                ui.add_space(2.0);
                                ui.checkbox(
                                    &mut self.config.security.propagate_motw,
                                    tr(lang, Msg::CheckboxPropagateMotw),
                                );
                                ui.checkbox(
                                    &mut self.config.security.warn_dangerous_extensions,
                                    tr(lang, Msg::CheckboxDangerousExt),
                                );
                                ui.checkbox(
                                    &mut self.config.security.only_show_critical_risks,
                                    tr(lang, Msg::CheckboxOnlyCritical),
                                );
                                ui.checkbox(
                                    &mut self.config.security.block_rtlo_names,
                                    tr(lang, Msg::CheckboxBlockRtlo),
                                );
                                ui.checkbox(
                                    &mut self.config.security.amsi_scan_enabled,
                                    tr(lang, Msg::CheckboxAmsiScan),
                                );
                                let mut defender_scan = self
                                    .config
                                    .security
                                    .defender_scan_before_extract
                                    && !self.config.security.skip_defender_protection;
                                if ui
                                    .checkbox(
                                        &mut defender_scan,
                                        tr(lang, Msg::CheckboxDefenderScan),
                                    )
                                    .changed()
                                {
                                    self.config.security.defender_scan_before_extract =
                                        defender_scan;
                                    self.config.security.skip_defender_protection = false;
                                }
                                ui.add_space(6.0);
                                let mut require_hello =
                                    self.config.require_windows_hello_for_vault;
                                if ui
                                    .checkbox(
                                        &mut require_hello,
                                        tr(lang, Msg::CheckboxVaultHello),
                                    )
                                    .changed()
                                {
                                    let _ = self.apply_require_windows_hello(require_hello);
                                }
                                if !self.vault_hello_status.is_empty() {
                                    ui.colored_label(pal.danger, &self.vault_hello_status);
                                }
                                // Phase 3.4: 恢复默认安全策略 button
                                ui.add_space(6.0);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::BtnResetSecurityPolicy)),
                                    )
                                    .on_hover_text(tr(lang, Msg::SecurityResetTip))
                                    .clicked()
                                    {
                                        self.config.security =
                                            hyperzip_core::security::SecurityPolicy::default();
                                        let _ = self.config.save();
                                    }
                                });
                            });
                        }

                        SettingsTab::Vault => {
                            theme::settings_card(ui, &pal, |ui| {
                                self.render_vault_panel(ui, &pal);
                            });
                        }

                        SettingsTab::About => {
                            const GITHUB_URL: &str = "https://github.com/ns2250225/hyperZip";
                            theme::settings_card(ui, &pal, |ui| {
                                ui.label(
                                    RichText::new("HyperZip")
                                        .size(19.0)
                                        .strong()
                                        .color(pal.text),
                                );
                                ui.label(
                                    RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                        .size(12.0)
                                        .color(pal.text_muted),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(tr(lang, Msg::AboutSummary))
                                        .size(13.0)
                                        .color(pal.text),
                                );
                                theme::settings_divider(ui, &pal);
                                ui.horizontal(|ui| {
                                    ui.strong(tr(lang, Msg::AboutRepoLabel));
                                    ui.hyperlink_to(GITHUB_URL, GITHUB_URL);
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::AboutCopyUrl)).small(),
                                    )
                                    .clicked()
                                    {
                                        ui.ctx().copy_text(GITHUB_URL.to_string());
                                        self.status_message =
                                            tr(lang, Msg::AboutUrlCopied).to_string();
                                        self.status_is_error = false;
                                    }
                                });
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.strong(tr(lang, Msg::AboutLicenseLabel));
                                    ui.label(
                                        RichText::new("MIT OR Apache-2.0").color(pal.text),
                                    );
                                });
                                theme::settings_divider(ui, &pal);
                                ui.label(
                                    RichText::new(tr(lang, Msg::AboutCredits))
                                        .size(12.5)
                                        .color(pal.text_muted),
                                );
                            });

                            ui.add_space(10.0);
                            theme::settings_card(ui, &pal, |ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::LabelDevTools))
                                        .strong()
                                        .size(13.5)
                                        .color(pal.text),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        tr(lang, Msg::DevStatsLine)
                                            .replace("{ms}", &format!("{:.1}", self.startup_ms))
                                            .replace("{simd}", &self.simd.best_path)
                                            .replace("{cores}", &self.topo.logical_cores.to_string())
                                            .replace("{hybrid}", &if self.topo.is_hybrid {
                                                format!(
                                                    " ({}P + {}E)",
                                                    self.topo.p_core_cpu_set_ids.len(),
                                                    self.topo.e_core_cpu_set_ids.len()
                                                )
                                            } else {
                                                String::new()
                                            }),
                                    )
                                    .size(12.5)
                                    .color(pal.text_muted),
                                );
                                ui.add_space(4.0);
                                let data_dir =
                                    hyperzip_core::config::data_dir().display().to_string();
                                let config_path =
                                    hyperzip_core::config::config_path().display().to_string();
                                ui.horizontal_wrapped(|ui| {
                                    ui.strong(tr(lang, Msg::AboutDataDirLabel));
                                    ui.label(
                                        RichText::new(&data_dir)
                                            .size(12.0)
                                            .monospace()
                                            .color(pal.text_muted),
                                    )
                                    .on_hover_text(&data_dir);
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.strong(tr(lang, Msg::AboutConfigPathLabel));
                                    ui.label(
                                        RichText::new(&config_path)
                                            .size(12.0)
                                            .monospace()
                                            .color(pal.text_muted),
                                    )
                                    .on_hover_text(&config_path);
                                });
                                if !self.entries.is_empty() {
                                    ui.add_space(8.0);
                                    if theme::btn(
                                        ui,
                                        &pal,
                                        theme::Btn::new(tr(lang, Msg::BtnClearCurrentList)),
                                    )
                                    .clicked()
                                    {
                                        self.current_path = None;
                                        self.archive_info = None;
                                        self.entries = Arc::new(Vec::new());
                                        self.entry_name_lower = Arc::new(Vec::new());
                                        self.filtered_indices.clear();
                                        self.filter_seq = self.filter_seq.wrapping_add(1);
                                        self.filter_pending = false;
                                        self.filter_progress = false;
                                        self.filter_debounce_deadline = None;
                                        self.selected_indices.clear();
                                        self.last_selected_row = None;
                                        // 与 open_archive 的状态复位保持一致：清空列表后
                                        // 风险报告/健康度不再残留，避免空列表仍显示 ⚠ 徽章。
                                        self.health_cancel.cancel();
                                        self.health_scanning = false;
                                        self.health_report = None;
                                        self.health_error = None;
                                        self.risk_report = None;
                                        self.risk_panel_open = false;
                                        self.current_dir.clear();
                                        self.show_search_opts = false;
                                        self.close_preview();
                                        self.status_message =
                                            tr(lang, Msg::CurrentListCleared).to_string();
                                        self.status_is_error = false;
                                    }
                                }
                            });
                        }
                    }
                        ui.add_space(6.0);
                    });

                ui.add_space(6.0);
                // Align::Center makes a horizontal layout claim all remaining height,
                // leaving a blank band above the footer in this auto-sized window.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if theme::btn(
                        ui,
                        &pal,
                        theme::Btn::new(tr(lang, Msg::BtnSaveSettings)).primary(),
                    )
                    .clicked()
                    {
                        let _ = self.config.save();
                        self.dialog = ActiveDialog::None;
                    }
                });
            });
        if header_close {
            self.request_close_settings();
        }
    }

    fn render_password_dialog(&mut self, ctx: &Context) {
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        if !self.password_clip_checked {
            self.password_clip_checked = true;
            self.password_clip_hint.clear();
            if self.session_password.is_empty() {
                if let Some(clip) = clipboard_read_password() {
                    if looks_like_password(&clip) {
                        self.password_clip_hint = tr(lang, Msg::PwdClipboardRecognized)
                            .replace("{preview}", &preview_clip(&clip));
                        self.session_password = clip;
                    } else {
                        self.password_clip_hint =
                            tr(lang, Msg::PwdClipboardHint).to_string();
                    }
                }
            }
        }
        let mut header_close = false;
        let modal_w = theme::modal_width(ctx, 460.0);
        theme::modal_shell(ctx, "hz_dialog_password", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 48.0).max(280.0));
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::PwdTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    header_close = true;
                }
                ui.add_space(12.0);
                ui.label(tr(lang, Msg::PwdPromptLabel));
                let mut enter_pressed = false;
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        theme::text_input(&mut self.session_password)
                            .password(!self.show_session_password)
                            .hint_text(tr(lang, Msg::PasswordHint))
                            .desired_width(240.0),
                    );
                    ui.toggle_value(&mut self.show_session_password, tr(lang, Msg::BtnShow))
                        .on_hover_text(if self.show_session_password { tr(lang, Msg::BtnHidePassword) } else { tr(lang, Msg::BtnShowPassword) });
                    enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                ui.horizontal(|ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnPasteClipboardPassword))).clicked() {
                        if let Some(clip) = clipboard_read_password() {
                            self.session_password = clip.clone();
                            self.password_clip_hint =
                                tr(lang, Msg::PwdClipboardPasted).replace("{preview}", &preview_clip(&clip));
                        } else {
                            self.password_clip_hint = tr(lang, Msg::PwdClipboardEmpty).to_string();
                        }
                    }
                    if !self.password_clip_hint.is_empty() {
                        ui.label(RichText::new(&self.password_clip_hint).small().weak());
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnGenerateRandomPassword)).small())
                        .on_hover_text(tr(lang, Msg::BtnGenerateRandomPasswordTip))
                        .clicked()
                    {
                        let pw = hyperzip_core::password::generate_strong_password(
                            &hyperzip_core::password::PasswordGenOptions::default(),
                        );
                        self.session_password = pw.as_str().to_string();
                        self.show_session_password = true;
                        self.password_clip_hint = tr(lang, Msg::PwdGeneratedFilled).to_string();
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnGeneratePassphrase)).small())
                        .on_hover_text(tr(lang, Msg::BtnGeneratePassphraseTip))
                        .clicked()
                    {
                        let pw = hyperzip_core::password::generate_strong_passphrase(
                            &hyperzip_core::password::PassphraseOptions {
                                words: 6,
                                separator: "-".to_string(),
                                include_number: true,
                                capitalize: false,
                            },
                        );
                        self.session_password = pw.as_str().to_string();
                        self.show_session_password = true;
                        self.password_clip_hint = tr(lang, Msg::PwdGeneratedFilled).to_string();
                    }
                });
                ui.add_space(6.0);
                ui.checkbox(
                    &mut self.remember_session_password,
                    tr(lang, Msg::PwdSaveToVault),
                )
                .on_hover_text(tr(lang, Msg::PwdSaveToVaultTip));
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnUnlock)).primary()).clicked()
                        || enter_pressed
                    {
                        self.dialog = ActiveDialog::None;
                        if let Some(p) = self.current_path.clone() {
                            self.open_archive(p);
                        }
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                        self.dialog = ActiveDialog::None;
                    }
                });
            });
        if header_close {
            self.dialog = ActiveDialog::None;
        }
    }

    fn render_conflict_dialog(&mut self, ctx: &Context) {
        let Some(pending) = self.pending_conflict.clone() else {
            self.dialog = ActiveDialog::None;
            return;
        };
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let mut chosen: Option<hyperzip_core::config::ExtractConflictPolicy> = None;
        let mut cancel = false;
        let modal_w = theme::modal_width(ctx, 640.0);
        theme::modal_shell(ctx, "hz_dialog_conflict", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 48.0).max(280.0));
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::ConflictTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    cancel = true;
                }
                ui.add_space(8.0);
                ui.label(
                    tr(lang, Msg::ConflictListPrompt)
                        .replace("{dir}", &pending.dest.display().to_string())
                        .replace("{count}", &pending.count.to_string()),
                );
                if !pending.conflicts.is_empty() {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .max_height(140.0)
                        .show(ui, |ui| {
                            for p in &pending.conflicts {
                                ui.label(RichText::new(format!("• {p}")).small());
                            }
                            if pending.count > pending.conflicts.len() {
                                ui.label(
                                    RichText::new(
                                        tr(lang, Msg::ConflictMoreFiles)
                                            .replace("{count}", &(pending.count - pending.conflicts.len()).to_string()),
                                    )
                                    .small()
                                    .weak(),
                                );
                            }
                        });
                }
                ui.add_space(6.0);
                ui.checkbox(&mut self.conflict_remember, tr(lang, Msg::CheckboxRememberChoice));
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    use hyperzip_core::config::ExtractConflictPolicy as Policy;
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnAutoRename)).primary()).clicked() {
                        chosen = Some(Policy::AutoRename);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnSkipExisting))).clicked() {
                        chosen = Some(Policy::Skip);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnOverwriteExisting))).clicked() {
                        chosen = Some(Policy::Overwrite);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancelExtract))).clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel {
            self.pending_conflict = None;
            self.dialog = ActiveDialog::None;
            self.status_message = tr(lang, Msg::ExtractCancelled).to_string();
            self.status_is_error = false;
            return;
        }
        if let Some(policy) = chosen {
            use hyperzip_core::config::ExtractConflictPolicy as Policy;
            if self.conflict_remember {
                self.config.extract_conflict_policy = policy;
                let _ = self.config.save();
            }
            let overwrite = match policy {
                Policy::Overwrite => OverwritePolicy::Overwrite,
                Policy::Skip => OverwritePolicy::Skip,
                Policy::AutoRename => OverwritePolicy::AutoRename,
                Policy::Ask => OverwritePolicy::AutoRename,
            };
            self.pending_conflict = None;
            self.dialog = ActiveDialog::None;
            if pending.to_queue {
                if let Some(mut opts) = pending.extract_opts {
                    opts.overwrite_policy = overwrite;
                    let name = pending
                        .archive_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| pending.archive_path.display().to_string());
                    self.enqueue(QueueOp::Extract {
                        archive_path: pending.archive_path,
                        dest: pending.dest,
                        opts,
                    });
                    self.queue_panel_open = true;
                    self.status_message = tr(self.config.language, Msg::EnqueueExtractDone)
                        .replace("{name}", &name);
                    self.status_is_error = false;
                }
            } else {
                self.spawn_extract_with(
                    pending.archive_path,
                    pending.dest,
                    pending.smart,
                    pending.selected_entries,
                    overwrite,
                );
            }
        }
    }

    /// Modal shown when a split-volume archive cannot be fully discovered because a part
    /// is missing from the expected location. Offers to relocate the missing file via a
    /// native file picker and copy it next to the first volume, then retry the operation.
    fn render_missing_volume_dialog(&mut self, ctx: &Context) {
        let Some((archive, missing_name)) = self.pending_missing_volume.clone() else {
            self.dialog = ActiveDialog::None;
            return;
        };
        let mut header_close = false;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let modal_w = theme::modal_width(ctx, 520.0);
        theme::modal_shell(ctx, "hz_dialog_missing_volume", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 48.0).max(280.0));
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::MissingVolumeTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    header_close = true;
                }
                ui.add_space(8.0);
                ui.label(
                    tr(lang, Msg::MissingVolumePrompt)
                        .replace("{archive}", &archive.display().to_string())
                        .replace("{name}", &missing_name),
                );
                ui.add_space(8.0);
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnRelocateVolume)).primary()).clicked() {
                        self.dialog = ActiveDialog::None;
                        self.relocate_missing_volume(&archive, &missing_name);
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                        self.pending_missing_volume = None;
                        self.dialog = ActiveDialog::None;
                    }
                });
            });
        if header_close {
            self.pending_missing_volume = None;
            self.dialog = ActiveDialog::None;
        }
    }
}

impl HyperZipApp {
    /// Re-register the shell integration so the registry reflects the current config
    /// overrides (parity with the Standard's `refresh_shell_menu` command). Does not
    /// re-take archive file associations, matching Standard.
    pub(crate) fn refresh_shell_menu(&mut self) -> Result<(), String> {
        self.register_shell_menu(false)
    }

    /// Register (or refresh) the shell integration, optionally taking file associations.
    pub(crate) fn register_shell_menu(&mut self, associate_extensions: bool) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe.parent().unwrap_or_else(|| Path::new("."));
        let cli = dir.join("hzip.exe");
        let dll = dir.join("hyperzip_shell.dll");
        let dll_opt = if dll.exists() { Some(dll.as_path()) } else { None };
        let builtin: Vec<hyperzip_win::shell_reg::BuiltinItemOverride> = self
            .config
            .shell_builtin_overrides
            .iter()
            .map(|o| hyperzip_win::shell_reg::BuiltinItemOverride {
                verb: o.verb.clone(),
                enabled: o.enabled,
                order: o.order,
                submenu: o.submenu.clone(),
            })
            .collect();
        let custom: Vec<hyperzip_win::shell_reg::CustomMenuItem> = self
            .config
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
        // Refreshing the menu must not re-take file associations.
        hyperzip_win::shell_reg::register_shell_integration(
            &exe,
            &cli,
            dll_opt,
            associate_extensions,
            &builtin,
            &custom,
        )
        .map_err(|e| e.to_string())?;
        let _ = hyperzip_win::shell_reg::set_active_exe(&exe);
        Ok(())
    }

    fn render_diff_dialog(&mut self, ctx: &Context) {
        let mut close_clicked = false;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let modal_w = theme::modal_width(ctx, 860.0);
        theme::modal_shell(ctx, "hz_dialog_diff", &pal, modal_w, |ui| {
                ui.set_min_width((modal_w - 48.0).max(280.0));
                if theme::modal_header(
                    ui,
                    &pal,
                    tr(lang, Msg::DiffTitle),
                    tr(lang, Msg::BtnClose),
                ) {
                    close_clicked = true;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(tr(lang, Msg::DiffBaseLabel));
                    ui.add(
                        theme::text_input(&mut self.diff_base)
                            .desired_width(380.0)
                            .hint_text(tr(lang, Msg::DiffHint)),
                    );
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter(
                                tr(lang, Msg::FilterArchives),
                                hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                            )
                            .pick_file()
                        {
                            self.diff_base = p.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr(lang, Msg::DiffTargetLabel));
                    ui.add(
                        theme::text_input(&mut self.diff_target)
                            .desired_width(380.0)
                            .hint_text(tr(lang, Msg::DiffHint)),
                    );
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnBrowse))).clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter(
                                tr(lang, Msg::FilterArchives),
                                hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                            )
                            .pick_file()
                        {
                            self.diff_target = p.to_string_lossy().into_owned();
                        }
                    }
                    if let Some(cur) = self.current_path.clone() {
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnUseCurrentArchive)))
                            .on_hover_text(tr(lang, Msg::UseCurrentArchiveTip))
                            .clicked()
                        {
                            self.diff_target = cur.to_string_lossy().into_owned();
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.label(tr(lang, Msg::DiffBasePasswordLabel));
                    ui.add(
                        theme::text_input(&mut self.diff_base_password)
                            .password(true)
                            .desired_width(220.0)
                            .hint_text(tr(lang, Msg::DiffPasswordFallbackHint)),
                    );
                    ui.label(tr(lang, Msg::DiffTargetPasswordLabel));
                    ui.add(
                        theme::text_input(&mut self.diff_target_password)
                            .password(true)
                            .desired_width(220.0)
                            .hint_text(tr(lang, Msg::DiffPasswordFallbackHint)),
                    );
                });
                ui.checkbox(
                    &mut self.diff_include_identical,
                    tr(lang, Msg::DiffIncludeIdentical),
                );

                ui.horizontal(|ui| {
                    if theme::btn(
                        ui,
                        &pal,
                        theme::Btn::new(tr(lang, Msg::BtnStartDiff)).primary().enabled(!self.busy),
                    )
                    .clicked()
                    {
                        self.run_diff();
                    }
                    if self.busy {
                        ui.spinner();
                    }
                });

                if !self.diff_status.is_empty() {
                    ui.label(RichText::new(&self.diff_status).weak());
                }

                if let Some(rep) = self.diff_report.clone() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(
                            pal.ok,
                            tr(lang, Msg::DiffAdded).replace("{count}", &rep.added_count.to_string()),
                        );
                        ui.colored_label(
                            pal.warn,
                            tr(lang, Msg::DiffModified).replace("{count}", &(rep.modified_count + rep.size_changed_count).to_string()),
                        );
                        ui.colored_label(
                            pal.danger,
                            tr(lang, Msg::DiffRemoved).replace("{count}", &rep.removed_count.to_string()),
                        );
                        ui.label(tr(lang, Msg::DiffUnchanged).replace("{count}", &rep.identical_count.to_string()));
                        ui.label(
                            tr(lang, Msg::DiffAddedBytes)
                                .replace("{added}", &fmt_bytes(rep.added_bytes))
                                .replace("{reused}", &fmt_bytes(rep.identical_bytes)),
                        );
                    });

                    let patchable = rep.added_count
                        + rep.modified_count
                        + rep.size_changed_count
                        > 0;
                    if patchable {
                        ui.horizontal(|ui| {
                            if theme::btn(
                                ui,
                                &pal,
                                theme::Btn::new(tr(lang, Msg::BtnGeneratePatch))
                                    .primary()
                                    .enabled(!self.busy),
                            )
                            .clicked()
                            {
                                let mut dlg =
                                    rfd::FileDialog::new().set_file_name("patch.zip");
                                for (name, exts) in
                                    hyperzip_core::types::ArchiveFormat::save_dialog_formats()
                                {
                                    dlg = dlg.add_filter(*name, *exts);
                                }
                                if let Some(out) = dlg.save_file() {
                                    self.run_build_patch(out);
                                }
                            }
                            ui.label(
                                RichText::new(tr(lang, Msg::PatchHint))
                                    .small()
                                    .weak(),
                            );
                        });
                    }

                    egui::ScrollArea::both()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            egui::Grid::new("diff_report_grid")
                                .striped(true)
                                .spacing([16.0, 4.0])
                                .show(ui, |ui| {
                                    ui.strong(tr(lang, Msg::DiffColStatus));
                                    ui.strong(tr(lang, Msg::DiffColPath));
                                    ui.strong(tr(lang, Msg::DiffColBaseSize));
                                    ui.strong(tr(lang, Msg::DiffColTargetSize));
                                    ui.end_row();
                                    for e in &rep.entries {
                                        let (label, color) = match e.kind {
                                            DiffKind::Added => (tr(lang, Msg::DiffStatusAdded), pal.ok),
                                            DiffKind::Removed => (tr(lang, Msg::DiffStatusRemoved), pal.danger),
                                            DiffKind::Modified => (tr(lang, Msg::DiffStatusModified), pal.warn),
                                            DiffKind::SizeChanged => (tr(lang, Msg::DiffStatusSizeChanged), pal.warn),
                                            DiffKind::Identical => {
                                                (tr(lang, Msg::DiffStatusUnchanged), pal.text_muted)
                                            }
                                        };
                                        ui.colored_label(color, label);
                                        ui.label(&e.path);
                                        ui.label(
                                            e.base_size
                                                .map(fmt_bytes)
                                                .unwrap_or_else(|| "—".to_string()),
                                        );
                                        ui.label(
                                            e.target_size
                                                .map(fmt_bytes)
                                                .unwrap_or_else(|| "—".to_string()),
                                        );
                                        ui.end_row();
                                    }
                                });
                        });
                }
                ui.add_space(6.0);
            });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }
}
