use super::*;

impl HyperZipApp {
    pub(super) fn render_settings_appearance(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &Context,
        lang: Language,
        pal: &theme::Palette,
    ) {
        let dark_now = self.is_dark();

        theme::settings_card(ui, pal, |ui| {
            theme::settings_row(
                ui,
                pal,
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
                    pal,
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
                    pal,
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
                    pal,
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
        theme::settings_card(ui, pal, |ui| {
            let mut accent_changed = false;
            let cur_seed = theme::resolve_seed(&self.config, dark_now);
            let cur_hex = format!("#{:02x}{:02x}{:02x}", cur_seed.0, cur_seed.1, cur_seed.2);
            let cur_name = ACCENT_CHOICES
                .iter()
                .find(|(_, hex)| {
                    theme::parse_hex_color(hex)
                        .map(|c| (c.r(), c.g(), c.b()) == (cur_seed.0, cur_seed.1, cur_seed.2))
                        .unwrap_or(false)
                })
                .map(|(name, _)| *name);
            theme::settings_row(
                ui,
                pal,
                theme::Icon::Droplet,
                tr(lang, Msg::LabelAccent),
                Some(tr(lang, Msg::AccentHint)),
                |ui| {
                    let using_system_accent = self.config.theme_accent.trim().is_empty()
                        && self.config.theme_sync_system_accent
                        && hyperzip_win::theme::system_accent_color().is_some();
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
                        .corner_radius(egui::CornerRadius::same(pal.radius_sm))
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
                    let col = theme::parse_hex_color(hex).unwrap_or(pal.text_muted);
                    let is_selected = !self.settings_custom_open
                        && theme::parse_hex_color(hex)
                            .map(|c| (c.r(), c.g(), c.b()) == (cur_seed.0, cur_seed.1, cur_seed.2))
                            .unwrap_or(false);
                    if theme::accent_swatch(ui, col, is_selected, name).clicked() {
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
                let before_hex = theme::color_to_hex(theme::accent(&self.config, dark_now));
                self.config.theme_sync_system_accent = follow;
                if follow {
                    self.config.theme_accent.clear();
                    let seed = theme::resolve_seed(&self.config, dark_now);
                    self.settings_hex_input =
                        format!("#{:02x}{:02x}{:02x}", seed.0, seed.1, seed.2);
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
                            let (irect, _) = ui
                                .allocate_exact_size(egui::vec2(16.0, 20.0), egui::Sense::hover());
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
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::btn(
                                        ui,
                                        pal,
                                        theme::Btn::new(tr(lang, Msg::BtnResetDefaultsSmall))
                                            .small(),
                                    )
                                    .clicked()
                                    {
                                        self.config.theme_accent.clear();
                                        self.config.theme_sync_system_accent = true;
                                        let seed = theme::resolve_seed(&self.config, dark_now);
                                        self.settings_hex_input =
                                            format!("#{:02x}{:02x}{:02x}", seed.0, seed.1, seed.2);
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
                                theme::text_input(&mut self.settings_hex_input)
                                    .desired_width(92.0)
                                    .hint_text("#RRGGBB"),
                            );
                            if hex_resp.changed() {
                                let raw = self.settings_hex_input.trim().to_string();
                                if let Some(c) = theme::parse_hex_color(&raw) {
                                    let nr = [c.r(), c.g(), c.b()];
                                    if nr != [start.0, start.1, start.2] {
                                        new_rgb = Some(nr);
                                    }
                                } else {
                                    hex_invalid = true;
                                }
                            }
                        });
                        if hex_invalid && !self.settings_hex_input.trim().is_empty() {
                            ui.label(
                                RichText::new(tr(lang, Msg::HexFormatInvalid))
                                    .size(11.0)
                                    .color(pal.danger),
                            );
                        }
                        if let Some(nr) = new_rgb {
                            let hex = format!("#{:02x}{:02x}{:02x}", nr[0], nr[1], nr[2]);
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
        theme::settings_card(ui, pal, |ui| {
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
                pal,
                theme::Icon::WindowBackdrop,
                tr(lang, Msg::LabelMaterial),
                Some(tr(lang, Msg::MaterialHint)),
                |ui| {
                    if let Some(m) = theme::check_dropdown(
                        ui,
                        pal,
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
                self.config.theme_material = m.config_value().to_string();
                self.applied_material = None;
                self.apply_theme(ctx);
                let _ = self.config.save();
                ctx.request_repaint();
            }
        });

        ui.add_space(10.0);

        // 背景色调
        theme::settings_card(ui, pal, |ui| {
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
                pal,
                theme::Icon::Palette,
                tr(lang, Msg::LabelTint),
                Some(tr(lang, Msg::TintHint)),
                |ui| {
                    if let Some(t) =
                        theme::check_dropdown(ui, pal, "settings_tint", 168.0, cur_tint, &tint_opts)
                    {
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
        theme::settings_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                theme::settings_row(
                    ui,
                    pal,
                    theme::Icon::Sliders,
                    tr(lang, Msg::LabelTweak),
                    Some(tr(lang, Msg::TweakHint)),
                    |_ui| {},
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Phase 3.8: 重置默认 button
                    if theme::btn(
                        ui,
                        pal,
                        theme::Btn::new(tr(lang, Msg::BtnResetAppearance)).small(),
                    )
                    .on_hover_text(tr(lang, Msg::TweakResetTip))
                    .clicked()
                    {
                        // 与 HyperConfig::default() 保持一致，
                        // 避免重置后与首次启动的出厂外观出现差异。
                        let defaults = hyperzip_core::config::HyperConfig::default();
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
                    let mut opacity_pct =
                        (self.config.theme_opacity.clamp(0.25, 1.0) * 100.0).round();
                    if theme::fluent_slider(
                        ui,
                        pal,
                        &mut opacity_pct,
                        25.0..=100.0,
                        1.0,
                        200.0,
                        "%",
                        0,
                    )
                    .changed()
                    {
                        self.config.theme_opacity = opacity_pct / 100.0;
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
                        pal,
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
                    if theme::fluent_slider(ui, pal, &mut row_h, 22.0..=44.0, 1.0, 200.0, " px", 0)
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
                    let cur_scale = self.config.ui_scale.clamp(0.75, 1.75);
                    let cur_level = SCALE_LEVELS
                        .iter()
                        .min_by(|a, b| (a.0 - cur_scale).abs().total_cmp(&(b.0 - cur_scale).abs()))
                        .map(|(v, _)| *v)
                        .unwrap_or(1.0);
                    if let Some(t) = theme::check_dropdown(
                        ui,
                        pal,
                        "settings_ui_scale",
                        168.0,
                        cur_level,
                        &SCALE_LEVELS,
                    ) {
                        if (t - cur_scale).abs() > 0.005 {
                            self.config.ui_scale = t;
                            ctx.set_zoom_factor(t);
                            self.pending_scale_confirm = Some(PendingScaleConfirm {
                                applied: t,
                                previous: cur_scale,
                                deadline: Instant::now() + std::time::Duration::from_secs(10),
                            });
                            ctx.request_repaint();
                        }
                    }
                    ui.end_row();

                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(lang, Msg::ScaleShortcutHint))
                                .size(11.0)
                                .color(pal.text_subtle),
                        );
                        if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnReset100)).small())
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
}
