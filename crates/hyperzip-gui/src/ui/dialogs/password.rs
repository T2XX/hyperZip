use super::*;

pub(super) fn render_password_strength_bar(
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
    pub(super) fn render_password_dialog(&mut self, ctx: &Context) {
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
                        self.password_clip_hint = tr(lang, Msg::PwdClipboardHint).to_string();
                    }
                }
            }
        }
        let mut header_close = false;
        let modal_w = theme::modal_width(ctx, 460.0);
        theme::modal_shell(ctx, "hz_dialog_password", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(ui, &pal, tr(lang, Msg::PwdTitle), tr(lang, Msg::BtnClose)) {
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
                    .on_hover_text(if self.show_session_password {
                        tr(lang, Msg::BtnHidePassword)
                    } else {
                        tr(lang, Msg::BtnShowPassword)
                    });
                enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            ui.horizontal(|ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnPasteClipboardPassword)),
                )
                .clicked()
                {
                    if let Some(clip) = clipboard_read_password() {
                        self.session_password = clip.clone();
                        self.password_clip_hint = tr(lang, Msg::PwdClipboardPasted)
                            .replace("{preview}", &preview_clip(&clip));
                    } else {
                        self.password_clip_hint = tr(lang, Msg::PwdClipboardEmpty).to_string();
                    }
                }
                if !self.password_clip_hint.is_empty() {
                    ui.label(RichText::new(&self.password_clip_hint).small().weak());
                }
            });
            ui.horizontal_wrapped(|ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnGenerateRandomPassword)).small(),
                )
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
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnGeneratePassphrase)).small(),
                )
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
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnUnlock)).primary(),
                )
                .clicked()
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
}
