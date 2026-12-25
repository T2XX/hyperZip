use super::password::render_password_strength_bar;
use super::*;

impl HyperZipApp {
    pub(super) fn render_vault_panel(&mut self, ui: &mut egui::Ui, pal: &theme::Palette) {
        let lang = self.config.language;
        let mut require_hello = self.config.require_windows_hello_for_vault;
        if ui
            .checkbox(&mut require_hello, tr(lang, Msg::VaultRequireHello))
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
                    if theme::btn(
                        ui,
                        pal,
                        theme::Btn::new(tr(lang, Msg::BtnVaultLock)).small(),
                    )
                    .clicked()
                    {
                        self.vault_unlocked = false;
                        self.vault_entries.clear();
                        self.vault_hello_status.clear();
                    }
                });
            });
            ui.add_space(6.0);
        }

        if self.config.require_windows_hello_for_vault && !self.vault_unlocked {
            ui.colored_label(pal.warn, tr(lang, Msg::VaultLockedHint));
            ui.add_space(6.0);
            if theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnHelloUnlock)).primary(),
            )
            .clicked()
            {
                match PasswordVault::verify_with_windows_hello(tr(lang, Msg::HelloPrompt)) {
                    Ok(()) => {
                        self.vault_unlocked = true;
                        self.vault_hello_status.clear();
                        self.vault_entries = PasswordVault::open_default()
                            .map(|v| v.list())
                            .unwrap_or_default();
                    }
                    Err(e) => {
                        self.vault_hello_status =
                            tr(lang, Msg::HelloFailed).replace("{err}", &e.to_string());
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
                pal,
                theme::Btn::new(tr(lang, Msg::BtnShow))
                    .small()
                    .active(self.vault_show_password),
            )
            .on_hover_text(if self.vault_show_password {
                tr(lang, Msg::BtnHidePassword)
            } else {
                tr(lang, Msg::BtnShowPassword)
            })
            .clicked()
            {
                self.vault_show_password = !self.vault_show_password;
            }
            if theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnGenerateRandomPassword)).small(),
            )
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
            if theme::btn(
                ui,
                pal,
                theme::Btn::new(tr(lang, Msg::BtnGeneratePassphraseVault)).small(),
            )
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
            if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnSave)).primary()).clicked()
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
                            self.vault_status =
                                tr(lang, Msg::VaultSaveFailed).replace("{err}", &e.to_string());
                        }
                    },
                    Err(e) => {
                        self.vault_status =
                            tr(lang, Msg::VaultOpenFailed).replace("{err}", &e.to_string());
                    }
                }
            }
        });
        if !self.vault_new_password.is_empty() {
            render_password_strength_bar(ui, pal, &self.vault_new_password, lang);
        }
        if !self.vault_status.is_empty() {
            ui.label(
                RichText::new(&self.vault_status)
                    .small()
                    .color(pal.text_muted),
            );
        }
        ui.add_space(8.0);
        let entries = self.vault_entries.clone();
        for item in entries {
            ui.horizontal(|ui| {
                let date = item.created_at.get(..10).unwrap_or(&item.created_at);
                ui.label(
                    RichText::new(format!("[#{}] {} ({})", item.id, item.label, date))
                        .color(pal.text),
                );
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnCopy)).small()).clicked() {
                    match PasswordVault::open_default().and_then(|v| v.get_password(item.id)) {
                        Ok(Some(pw)) => match clipboard_write_secret(pw.as_str()) {
                            Ok(()) => {
                                self.vault_status =
                                    tr(lang, Msg::VaultCopiedItem).replace("{label}", &item.label);
                            }
                            Err(e) => {
                                self.vault_status =
                                    tr(lang, Msg::VaultCopyFailed).replace("{err}", &e.to_string());
                            }
                        },
                        Ok(None) => {
                            self.vault_status = tr(lang, Msg::VaultEntryMissing).to_string();
                        }
                        Err(e) => {
                            self.vault_status =
                                tr(lang, Msg::VaultReadFailed).replace("{err}", &e.to_string());
                        }
                    }
                }
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnEdit)).small()).clicked() {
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
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnDelete)).small()).clicked()
                {
                    if let Ok(mut v) = PasswordVault::open_default() {
                        let _ = v.remove(item.id);
                        self.vault_entries = v.list();
                        if self.vault_edit_id == Some(item.id) {
                            self.vault_edit_id = None;
                            self.vault_edit_password.clear();
                            self.vault_edit_show = false;
                        }
                        self.vault_status =
                            tr(lang, Msg::VaultDeletedItem).replace("{label}", &item.label);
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
                                .on_hover_text(if self.vault_edit_show {
                                    tr(lang, Msg::BtnHidePassword)
                                } else {
                                    tr(lang, Msg::BtnShowPassword)
                                });
                            let reveal_label =
                                if self.vault_edit_show && !self.vault_edit_password.is_empty() {
                                    tr(lang, Msg::BtnHide)
                                } else {
                                    tr(lang, Msg::BtnShowOriginal)
                                };
                            if theme::btn(ui, pal, theme::Btn::new(reveal_label).small()).clicked()
                            {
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
                                            self.vault_status =
                                                tr(lang, Msg::VaultEntryMissing).to_string();
                                        }
                                        Err(e) => {
                                            self.vault_status = tr(lang, Msg::VaultReadFailed)
                                                .replace("{err}", &e.to_string());
                                        }
                                    }
                                }
                            }
                        });
                        if !self.vault_edit_password.is_empty() {
                            render_password_strength_bar(ui, pal, &self.vault_edit_password, lang);
                        }
                        ui.horizontal(|ui| {
                            if theme::btn(
                                ui,
                                pal,
                                theme::Btn::new(tr(lang, Msg::BtnCancelSmall)).small(),
                            )
                            .clicked()
                            {
                                self.vault_edit_id = None;
                                self.vault_edit_password.clear();
                                self.vault_edit_show = false;
                            }
                            if theme::btn(
                                ui,
                                pal,
                                theme::Btn::new(tr(lang, Msg::BtnSaveSmall))
                                    .small()
                                    .primary(),
                            )
                            .clicked()
                            {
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
                                    Ok(mut v) => {
                                        match v.update(item.id, &label, new_password.as_deref()) {
                                            Ok(true) => {
                                                self.vault_entries = v.list();
                                                self.vault_edit_id = None;
                                                self.vault_edit_password.clear();
                                                self.vault_edit_show = false;
                                                self.vault_status =
                                                    tr(lang, Msg::VaultUpdated).to_string();
                                            }
                                            Ok(false) => {
                                                self.vault_status =
                                                    tr(lang, Msg::VaultEntryMissing).to_string();
                                            }
                                            Err(e) => {
                                                self.vault_status = tr(lang, Msg::VaultSaveFailed)
                                                    .replace("{err}", &e.to_string());
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        self.vault_status = tr(lang, Msg::VaultOpenFailed)
                                            .replace("{err}", &e.to_string());
                                    }
                                }
                            }
                        });
                    });
            }
        }
    }
}
