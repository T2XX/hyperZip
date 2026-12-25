use super::*;

mod appearance;
mod associations;
mod general;
mod security;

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

fn custom_accent_swatch(ui: &mut egui::Ui, selected: bool, tooltip: &str) -> egui::Response {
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

impl HyperZipApp {
    pub(super) fn render_settings_dialog(&mut self, ctx: &Context) {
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
                            (SettingsTab::Associations, tr(lang, Msg::TabAssociations)),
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
                    SettingsTab::General => self.render_settings_general(ui, ctx, lang, &pal),

                    SettingsTab::Associations => self.render_settings_associations(ui, lang, &pal),

                    SettingsTab::Appearance => self.render_settings_appearance(ui, ctx, lang, &pal),

                    SettingsTab::Security => self.render_settings_security(ui, lang, &pal),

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
                                    self.status_message = tr(lang, Msg::AboutUrlCopied).to_string();
                                    self.status_is_error = false;
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.strong(tr(lang, Msg::AboutLicenseLabel));
                                ui.label(
                                    RichText::new("MITNC-1.1 (Source-Available)").color(pal.text),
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
                                        .replace(
                                            "{hybrid}",
                                            &if self.topo.is_hybrid {
                                                format!(
                                                    " ({}P + {}E)",
                                                    self.topo.p_core_cpu_set_ids.len(),
                                                    self.topo.e_core_cpu_set_ids.len()
                                                )
                                            } else {
                                                String::new()
                                            },
                                        ),
                                )
                                .size(12.5)
                                .color(pal.text_muted),
                            );
                            ui.add_space(4.0);
                            let data_dir = hyperzip_core::config::data_dir().display().to_string();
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
}
