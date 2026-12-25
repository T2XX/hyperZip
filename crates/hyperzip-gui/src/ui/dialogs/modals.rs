use super::*;

impl HyperZipApp {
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
                    let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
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
            ActiveDialog::QuickHash => self.render_quick_hash_dialog(ctx),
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
    pub(super) fn close_active_modals(&mut self) {
        // 通用弹窗（feedback / confirm / prompt）位于最上层：先只关闭它们。
        if self.confirm_modal.is_some()
            || self.feedback_modal.is_some()
            || self.prompt_modal.is_some()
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
    pub(super) fn render_confirm_modal(&mut self, ctx: &Context) {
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
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnConfirm)).primary(),
                )
                .clicked()
                {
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
    pub(super) fn run_confirm_action(&mut self, action: ConfirmAction) {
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
    pub(super) fn render_feedback_modal(&mut self, ctx: &Context) {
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
            theme::modal_actions(ui, |ui| {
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
    pub(super) fn render_prompt_modal(&mut self, ctx: &Context) {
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
                let resp = ui.add(theme::text_input(&mut state.value).desired_width(f32::INFINITY));
                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    confirmed = true;
                }
            }
            ui.add_space(12.0);
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnConfirm)).primary(),
                )
                .clicked()
                {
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
            if value.is_empty() && matches!(&state.action, PromptAction::NewShellGroup(_)) {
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
                        self.modify_archive_async(arc, Vec::new(), Vec::new(), Some(Some(value)));
                    }
                }
                PromptAction::RenameEntry(old_path) => {
                    let input = value.replace('\\', "/").trim_matches('/').to_string();
                    if input.is_empty() {
                        return;
                    }
                    let new_full = if input.starts_with('/') {
                        input.trim_start_matches('/').to_string()
                    } else if !input.contains('/') {
                        if let Some((parent, _)) = old_path.rsplit_once('/') {
                            format!("{parent}/{input}")
                        } else {
                            input
                        }
                    } else {
                        input
                    };
                    if !new_full.is_empty() && new_full != old_path {
                        self.rename_move_entries_async(vec![(old_path, new_full)], None);
                    }
                }
                PromptAction::MoveEntries(paths) => {
                    let target_dir = value.replace('\\', "/").trim_matches('/').to_string();
                    if !paths.is_empty() {
                        self.rename_move_entries_async(Vec::new(), Some((paths, target_dir)));
                    }
                }
            }
        }
    }

    /// 界面缩放变更后的确认弹窗：显示倒计时，用户未点击「保留」或超时则自动恢复上一挡位，
    /// 防止缩放挡位选错导致界面无法操作（类似 Windows 显示分辨率确认）。
    pub(super) fn render_scale_confirm_dialog(&mut self, ctx: &Context) {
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
            let secs = remaining.as_secs() + if remaining.subsec_nanos() > 0 { 1 } else { 0 };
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
                                            &((pending.applied * 100.0).round() as i32).to_string(),
                                        )
                                        .replace("{seconds}", &secs.to_string()),
                                )
                                .size(13.5)
                                .color(pal.text),
                            );
                            ui.add_space(8.0);
                            // `.hz-progress-track`：高 4px、胶囊圆角、背景 --hz-state-press、填充 --hz-accent。
                            let (bar_rect, _) = ui
                                .allocate_exact_size(egui::vec2(412.0, 4.0), egui::Sense::hover());
                            let pill = egui::CornerRadius::same(2);
                            let track = theme::with_alpha(
                                if dark { Color32::WHITE } else { Color32::BLACK },
                                if dark { 0.10 } else { 0.08 },
                            );
                            ui.painter().rect_filled(bar_rect, pill, track);
                            let mut fill = bar_rect;
                            fill.max.x = bar_rect.min.x
                                + bar_rect.width()
                                    * (remaining.as_secs_f32() / 10.0).clamp(0.0, 1.0);
                            ui.painter().rect_filled(fill, pill, pal.accent);
                            ui.add_space(8.0);
                            // `.hz-field-row`：右对齐、按钮间距 12px、主按钮在最右。
                            theme::modal_actions(ui, |ui| {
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
    pub(super) fn render_readonly_drop_dialog(&mut self, ctx: &Context) {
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
                ui.label(
                    RichText::new(format!("  • {}", p.display()))
                        .small()
                        .color(pal.text_muted),
                );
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
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnRepackNowWithDropped)).primary(),
                )
                .clicked()
                {
                    choice = Some(ReadonlyDropChoice::RepackWithDropped);
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnRepackNow))).clicked() {
                    choice = Some(ReadonlyDropChoice::RepackAlone);
                }
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnKeepDroppedAside)),
                )
                .clicked()
                {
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
                        self.comp_output = compute_unique_archive_path_for_many(&dropped, "zip")
                            .to_string_lossy()
                            .into_owned();
                        self.comp_inputs = dropped;
                        self.dialog = ActiveDialog::Compress;
                    }
                }
            }
        }
    }

    pub(super) fn render_risk_confirm_dialog(&mut self, ctx: &Context) {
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
            ui.label(RichText::new(tr(lang, Msg::RiskFilePathDesc)).color(pal.text_muted));
            ui.add_space(8.0);
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::RiskCancelRecommended)).primary(),
                )
                .clicked()
                {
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
}
