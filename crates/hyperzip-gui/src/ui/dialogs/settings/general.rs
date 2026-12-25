use super::*;

impl HyperZipApp {
    pub(super) fn render_settings_general(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &Context,
        lang: Language,
        pal: &theme::Palette,
    ) {
        theme::settings_section_header(ui, pal, tr(lang, Msg::SectionFontLang));
        theme::settings_card(ui, pal, |ui| {
            let mut font_changed = false;
            theme::settings_row(
                ui,
                pal,
                theme::Icon::Sliders,
                tr(lang, Msg::LabelBaseFontSize),
                Some(tr(lang, Msg::BaseFontSizeHint)),
                |ui| {
                    let mut size = self.config.ui_font_size.clamp(11.0, 18.0);
                    if theme::fluent_slider(ui, pal, &mut size, 11.0..=18.0, 0.5, 200.0, " px", 1)
                        .changed()
                    {
                        self.config.ui_font_size = (size.clamp(11.0, 18.0) * 2.0).round() / 2.0;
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
                pal,
                theme::Icon::Globe,
                tr(lang, Msg::LabelLanguage),
                Some(tr(lang, Msg::LangSwitchHint)),
                |ui| {
                    new_lang = theme::check_dropdown(
                        ui,
                        pal,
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

        theme::settings_section_header(ui, pal, tr(lang, Msg::LabelExtractBehavior));
        theme::settings_card(ui, pal, |ui| {
            let preset_opts = [
                (
                    hyperzip_core::types::CompressionPreset::Fast,
                    tr(lang, Msg::PresetFastLabel),
                ),
                (
                    hyperzip_core::types::CompressionPreset::Balanced,
                    tr(lang, Msg::PresetBalancedLabel),
                ),
                (
                    hyperzip_core::types::CompressionPreset::Ultra,
                    tr(lang, Msg::PresetUltraLabel),
                ),
            ];
            let mut new_preset: Option<hyperzip_core::types::CompressionPreset> = None;
            theme::settings_row(
                ui,
                pal,
                theme::Icon::File,
                tr(lang, Msg::LabelDefaultPreset),
                Some(tr(lang, Msg::DefaultPresetHint)),
                |ui| {
                    new_preset = theme::check_dropdown(
                        ui,
                        pal,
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
                pal,
                theme::Icon::Folder,
                tr(lang, Msg::LabelSmartExtract),
                Some(tr(lang, Msg::SmartExtractHint)),
                |ui| {
                    if ui
                        .checkbox(&mut self.config.smart_extract_enabled, "")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                },
            );
            theme::settings_row(
                ui,
                pal,
                theme::Icon::ScopeArchive,
                tr(lang, Msg::LabelDeleteAfterExtract),
                None,
                |ui| {
                    if ui
                        .checkbox(&mut self.config.delete_archive_after_extract, "")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                },
            );
            theme::settings_row(
                ui,
                pal,
                theme::Icon::ScopeArchive,
                tr(lang, Msg::LabelAutoTryVault),
                Some(tr(lang, Msg::AutoTryVaultHint)),
                |ui| {
                    if ui.checkbox(&mut self.config.auto_try_vault, "").changed() {
                        let _ = self.config.save();
                    }
                },
            );
            theme::settings_row(
                ui,
                pal,
                theme::Icon::ScopeArchive,
                tr(lang, Msg::LabelRecordRecent),
                None,
                |ui| {
                    if ui
                        .checkbox(&mut self.config.record_recent_archives, "")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                },
            );
            theme::settings_row(
                ui,
                pal,
                theme::Icon::ScopeArchive,
                tr(lang, Msg::HealthAutoCheck),
                Some(tr(lang, Msg::HealthAutoCheckTip)),
                |ui| {
                    if ui
                        .checkbox(&mut self.config.auto_health_check, "")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                },
            );
            theme::settings_row(
                ui,
                pal,
                theme::Icon::ScopeArchive,
                tr(lang, Msg::HealthAutoCheckLarge),
                Some(tr(lang, Msg::HealthAutoCheckLargeTip)),
                |ui| {
                    if ui
                        .checkbox(&mut self.config.auto_health_check_large_files, "")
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
            let mut new_conflict: Option<hyperzip_core::config::ExtractConflictPolicy> = None;
            theme::settings_row(
                ui,
                pal,
                theme::Icon::File,
                tr(lang, Msg::LabelConflictPolicy),
                Some(tr(lang, Msg::ConflictPolicyHint)),
                |ui| {
                    new_conflict = theme::check_dropdown(
                        ui,
                        pal,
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

        theme::settings_section_header(ui, pal, tr(lang, Msg::LabelShellIntegration));
        theme::settings_card(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnRegisterShell))).clicked() {
                    match self.register_shell_menu(true) {
                        Ok(()) => {
                            self.status_message = tr(lang, Msg::ShellRegistered).to_string();
                            self.status_is_error = false;
                        }
                        Err(e) => {
                            self.status_message =
                                tr(lang, Msg::ShellRegisterFailed).replace("{err}", &e);
                            self.status_is_error = true;
                        }
                    }
                }
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnUnregisterShell))).clicked()
                {
                    match hyperzip_win::shell_reg::unregister_shell_integration() {
                        Ok(()) => {
                            self.status_message = tr(lang, Msg::ShellUnregistered).to_string();
                            self.status_is_error = false;
                        }
                        Err(e) => {
                            self.status_message = tr(lang, Msg::ShellUnregisterFailed)
                                .replace("{err}", &e.to_string());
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
            for (verb, _label, _cmd, _files_only) in hyperzip_win::shell_reg::BUILTIN_DEFS {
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
                    "02_extract_each" => tr(lang, Msg::ShellVerbExtractEach),
                    "03_extract_to" => tr(lang, Msg::ShellVerbExtractTo),
                    "04_add_zip" => tr(lang, Msg::ShellVerbAddZip),
                    "04b_add_each_zip" => tr(lang, Msg::ShellVerbAddEachZip),
                    "04c_convert_7z" => tr(lang, Msg::ShellVerbConvert7z),
                    "04d_convert_tar_zst" => tr(lang, Msg::ShellVerbConvertTarZst),
                    "05_add_7z" => tr(lang, Msg::ShellVerbAdd7z),
                    "06_add_custom" => tr(lang, Msg::ShellVerbAddCustom),
                    "07_hash" => tr(lang, Msg::ShellVerbHash),
                    "08_open_gui" => tr(lang, Msg::ShellVerbOpenGui),
                    _ => "",
                }
            };

            // Effective visual order (override.order, 0 = default index).
            let mut order_list: Vec<(usize, u32, String)> = hyperzip_win::shell_reg::BUILTIN_DEFS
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
                        ov.map(|o| o.submenu.trim().to_string()).unwrap_or_default(),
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
                opts.push((GROUP_NEW, tr(lang, Msg::ShellGroupNew).to_string()));
                let opt_refs: Vec<(usize, &str)> =
                    opts.iter().map(|(i, s)| (*i, s.as_str())).collect();

                ui.horizontal(|ui| {
                    if theme::btn(ui, pal, theme::Btn::new("↑").small().enabled(vis > 0))
                        .on_hover_text(tr(lang, Msg::ShellMoveUp))
                        .clicked()
                        && reorder.is_none()
                    {
                        reorder = Some((vis, -1));
                    }
                    if theme::btn(
                        ui,
                        pal,
                        theme::Btn::new("↓")
                            .small()
                            .enabled(vis + 1 < order_list.len()),
                    )
                    .on_hover_text(tr(lang, Msg::ShellMoveDown))
                    .clicked()
                        && reorder.is_none()
                    {
                        reorder = Some((vis, 1));
                    }
                    // 固定标签列宽，使各行的分组下拉框在右侧对齐。
                    const DROPDOWN_W: f32 = 170.0;
                    let label_w = (ui.available_width() - DROPDOWN_W - ui.spacing().item_spacing.x)
                        .max(120.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_w, 32.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.checkbox(&mut enabled, verb_label(&verb));
                        },
                    );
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
                        pal,
                        ("shell_group_sel", verb.as_str()),
                        DROPDOWN_W,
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
            let shell_dirty = self.config.shell_builtin_overrides != self.shell_overrides_snapshot;
            if shell_dirty {
                ui.label(
                    RichText::new(tr(lang, Msg::ShellUnsavedHint))
                        .size(12.0)
                        .color(pal.warn),
                );
            }
            if theme::btn(
                ui,
                pal,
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
                        self.status_message = tr(lang, Msg::ShellSavedApplied).to_string();
                        self.status_is_error = false;
                        // 与标准版一致：保存并应用后弹出反馈框。
                        self.feedback_modal = Some(FeedbackState {
                            title: tr(lang, Msg::ShellSavedApplied).to_string(),
                            message: tr(lang, Msg::ShellSavedApplied).to_string(),
                            is_error: false,
                        });
                    }
                    Err(e) => {
                        self.status_message =
                            tr(lang, Msg::ShellRegisterFailed).replace("{err}", &e);
                        self.status_is_error = true;
                        self.feedback_modal = Some(FeedbackState {
                            title: tr(lang, Msg::ShellSavedApplied).to_string(),
                            message: tr(lang, Msg::ShellRegisterFailed).replace("{err}", &e),
                            is_error: true,
                        });
                    }
                }
                self.shell_overrides_snapshot = self.config.shell_builtin_overrides.clone();
            }
        });
    }
}
