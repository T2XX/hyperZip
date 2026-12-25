use super::*;

impl HyperZipApp {
    pub(super) fn render_settings_associations(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        pal: &theme::Palette,
    ) {
        // Read each extension once per frame so the summary and the
        // list always agree.
        let states: Vec<(&str, hyperzip_win::shell_reg::ExtAssocState)> =
            hyperzip_win::shell_reg::ASSOCIABLE_EXTENSIONS
                .iter()
                .map(|e| (*e, hyperzip_win::shell_reg::extension_assoc_state(e)))
                .collect();
        let total = states.len();
        let owned = states.iter().filter(|(_, s)| s.is_registered()).count();
        let overridden = states.iter().filter(|(_, s)| s.is_blocked()).count();
        theme::settings_section_header(ui, pal, tr(lang, Msg::LabelDefaultArchiveApp));
        theme::settings_card(ui, pal, |ui| {
            ui.label(
                RichText::new(tr(lang, Msg::DefaultArchiveAppHint))
                    .size(11.5)
                    .color(pal.text_muted),
            );
            ui.add_space(6.0);
            let mut bulk: Option<bool> = None;
            ui.horizontal(|ui| {
                ui.add(
                    theme::text_input(&mut self.assoc_search)
                        .desired_width(200.0)
                        .hint_text(tr(lang, Msg::AssocSearchPlaceholder)),
                );
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::AssocBulkSetAll))).clicked() {
                    bulk = Some(true);
                }
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::AssocBulkClearAll))).clicked()
                {
                    bulk = Some(false);
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    tr(lang, Msg::DefaultArchiveAppStats)
                        .replace("{owned}", &owned.to_string())
                        .replace("{total}", &total.to_string()),
                )
                .size(12.0)
                .color(pal.text_muted),
            );
            if overridden > 0 {
                ui.label(
                    RichText::new(
                        tr(lang, Msg::DefaultArchiveAppOverridden)
                            .replace("{count}", &overridden.to_string()),
                    )
                    .size(12.0)
                    .color(pal.warn),
                );
            }
            ui.add_space(4.0);

            let filter = self.assoc_search.trim().to_lowercase();
            let mut toggle: Option<(String, bool)> = None;
            let mut shown = 0usize;
            for (ext, state) in &states {
                if !filter.is_empty() && !ext.contains(&filter) {
                    continue;
                }
                shown += 1;
                let registered = state.is_registered();
                ui.horizontal(|ui| {
                    let mut on = registered;
                    if ui.checkbox(&mut on, "").changed() {
                        toggle = Some(((*ext).to_string(), on));
                    }
                    ui.label(RichText::new(*ext).size(13.0).color(pal.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (text, color) = if state.is_blocked() {
                            (
                                tr(lang, Msg::AssocBlocked).replace(
                                    "{name}",
                                    state.effective_progid().unwrap_or_default(),
                                ),
                                pal.warn,
                            )
                        } else if let Some(progid) = state.effective_progid() {
                            let name = if progid == "HyperZip.Archive" {
                                "HyperZip"
                            } else {
                                progid
                            };
                            (
                                tr(lang, Msg::AssocCurrentDefault).replace("{name}", name),
                                if registered {
                                    pal.accent
                                } else {
                                    pal.text_muted
                                },
                            )
                        } else {
                            (tr(lang, Msg::AssocUnassigned).to_string(), pal.text_muted)
                        };
                        ui.label(RichText::new(text).size(11.5).color(color));
                    });
                });
            }
            if shown == 0 {
                ui.label(
                    RichText::new(tr(lang, Msg::AssocListEmpty))
                        .size(12.0)
                        .color(pal.text_muted),
                );
            }

            let mut outcome: Option<bool> = None;
            let mut error: Option<String> = None;
            if let Some((ext, on)) = toggle {
                match self.set_extension_assoc(&ext, on) {
                    Ok(()) => outcome = Some(on),
                    Err(e) => error = Some(e),
                }
            } else if let Some(on) = bulk {
                match self.set_all_extension_assoc(on) {
                    Ok(()) => outcome = Some(on),
                    Err(e) => error = Some(e),
                }
            }
            if let Some(e) = error {
                self.status_message = tr(lang, Msg::DefaultArchiveAppFailed).replace("{err}", &e);
                self.status_is_error = true;
            } else if let Some(on) = outcome {
                self.status_message = if on {
                    tr(lang, Msg::DefaultArchiveAppSet)
                } else {
                    tr(lang, Msg::DefaultArchiveAppCleared)
                }
                .to_string();
                self.status_is_error = false;
            }
        });
    }
}
