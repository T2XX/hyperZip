use super::*;

impl HyperZipApp {
    pub(super) fn handle_adv_top_action(&mut self, action: AdvTopAction) {
        match action {
            AdvTopAction::Diff => {
                if let Some(p) = self.current_path.clone() {
                    if self.diff_base.trim().is_empty() {
                        self.diff_base = p.to_string_lossy().into_owned();
                    }
                }
                self.dialog = ActiveDialog::Diff;
            }
            AdvTopAction::AddFiles => self.add_files_interactive(),
            AdvTopAction::AddFolder => self.add_folder_interactive(),
            AdvTopAction::Hash => self.dialog = ActiveDialog::Hash,
            AdvTopAction::ExtractQueue => self.queue_extract_interactive(),
            AdvTopAction::Repack => {
                if self.current_path.is_some() {
                    // 与标准版一致：Repack 默认目标格式为 ZIP。
                    self.repack_format_7z = false;
                    self.repack_modal_open = true;
                } else {
                    self.status_message =
                        tr(self.config.language, Msg::NeedArchiveFirst).to_string();
                    self.status_is_error = true;
                }
            }
            AdvTopAction::BatchConvert => {
                let sources = self.current_path.clone().into_iter().collect::<Vec<_>>();
                self.batch_convert_modal = Some(BatchConvertDialogState::new(
                    sources,
                    hyperzip_core::ArchiveFormat::SevenZ,
                ));
            }
            AdvTopAction::Recovery => self.dialog = ActiveDialog::Recovery,
        }
    }

    pub(super) fn build_adv_query(&self) -> String {
        fn size_expr(
            prefix: &str,
            op: &str,
            v1: &str,
            u1: &str,
            v2: &str,
            u2: &str,
        ) -> Option<String> {
            let op = op.trim();
            let v1 = v1.trim();
            if op.is_empty() || v1.is_empty() {
                return None;
            }
            let u1 = if u1.is_empty() { "mb" } else { u1 };
            if op == ".." {
                let v2 = v2.trim();
                if v2.is_empty() {
                    return None;
                }
                let u2 = if u2.is_empty() { "mb" } else { u2 };
                return Some(format!("{prefix}:{v1}{u1}..{v2}{u2}"));
            }
            Some(format!("{prefix}:{op}{v1}{u1}"))
        }

        let a = &self.adv;
        let mut parts: Vec<String> = Vec::new();
        for w in a.include.split_whitespace() {
            parts.push(w.to_string());
        }
        let phrase = a.phrase.trim();
        if !phrase.is_empty() {
            parts.push(format!("\"{}\"", phrase.replace('"', "")));
        }
        for w in a.exclude.split_whitespace() {
            parts.push(format!("!{w}"));
        }
        let ext_clean = a
            .ext
            .trim()
            .replace([',', ' '], ";")
            .split(';')
            .map(|s| s.trim().trim_start_matches('.'))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(";");
        if !ext_clean.is_empty() {
            parts.push(format!("ext:{ext_clean}"));
        }
        if !a.path.trim().is_empty() {
            parts.push(format!("path:{}", a.path.trim().trim_matches(['/', '\\'])));
        }
        if let Some(expr) = size_expr(
            "size",
            &a.size_op,
            &a.size_val,
            &a.size_unit,
            &a.size_val2,
            &a.size_unit2,
        ) {
            parts.push(expr);
        }
        if let Some(expr) = size_expr(
            "pisize",
            &a.pisize_op,
            &a.pisize_val,
            &a.pisize_unit,
            &a.pisize_val2,
            &a.pisize_unit2,
        ) {
            parts.push(expr);
        }
        let dm = match a.date_mode.as_str() {
            "today" | "yesterday" | "thisweek" | "lastweek" | "thismonth" | "lastmonth"
            | "thisyear" | "lastyear" => a.date_mode.clone(),
            "custom" => {
                let f = a.date_from.trim();
                let t = a.date_to.trim();
                if !f.is_empty() && !t.is_empty() {
                    format!("{f}..{t}")
                } else if !f.is_empty() {
                    f.to_string()
                } else if !t.is_empty() {
                    format!("..{t}")
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        };
        if !dm.is_empty() {
            parts.push(format!("dm:{dm}"));
        }
        for tok in &a.extra_tokens {
            let tok = tok.trim();
            if !tok.is_empty() {
                parts.push(tok.to_string());
            }
        }
        parts.join(" ")
    }

    pub(super) fn render_adv_search_modal(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) {
        if !self.adv_search_open {
            return;
        }
        let mut do_apply = false;
        let mut do_reset = false;
        let mut do_close = false;
        theme::modal_shell(ctx, "hz_dialog_adv_search", pal, 620.0, |ui| {
            ui.set_min_width(592.0);
            if theme::modal_header(
                ui,
                pal,
                tr(lang, Msg::AdvSearchTitle),
                tr(lang, Msg::BtnClose),
            ) {
                do_close = true;
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(lang, Msg::AdvSearchDesc))
                    .size(12.5)
                    .color(pal.text_muted),
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(470.0)
                .show(ui, |ui| {
                    egui::Grid::new("adv_search_grid")
                        .num_columns(2)
                        .spacing([14.0, 8.0])
                        .show(ui, |ui| {
                            let label_color = pal.text_muted;
                            ui.label(
                                RichText::new(tr(lang, Msg::AdvIncludeKeywords))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.add(
                                theme::text_input(&mut self.adv.include)
                                    .desired_width(430.0)
                                    .hint_text(tr(lang, Msg::AdvIncludeHint)),
                            );
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvPhrase))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.add(
                                theme::text_input(&mut self.adv.phrase)
                                    .desired_width(430.0)
                                    .hint_text(tr(lang, Msg::AdvPhraseHint)),
                            );
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvExclude))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.add(
                                theme::text_input(&mut self.adv.exclude)
                                    .desired_width(430.0)
                                    .hint_text(tr(lang, Msg::AdvExcludeHint)),
                            );
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvExtension))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.vertical(|ui| {
                                ui.add(
                                    theme::text_input(&mut self.adv.ext)
                                        .desired_width(430.0)
                                        .hint_text(tr(lang, Msg::AdvExtHint)),
                                );
                                ui.add_space(2.0);
                                ui.horizontal_wrapped(|ui| {
                                    for (label, exts) in [
                                        (
                                            tr(lang, Msg::AdvPresetImage),
                                            "png;jpg;jpeg;gif;webp;bmp;svg",
                                        ),
                                        (
                                            tr(lang, Msg::AdvPresetDoc),
                                            "pdf;doc;docx;xls;xlsx;ppt;pptx;txt;md",
                                        ),
                                        (
                                            tr(lang, Msg::AdvPresetCode),
                                            "rs;js;ts;py;go;c;cpp;h;java;json;toml;yaml",
                                        ),
                                        (
                                            tr(lang, Msg::AdvPresetMedia),
                                            "mp4;mkv;avi;mov;mp3;flac;wav;ogg",
                                        ),
                                        (
                                            tr(lang, Msg::AdvPresetArchive),
                                            "zip;7z;rar;tar;gz;zst;xz;bz2;iso",
                                        ),
                                    ] {
                                        if theme::pill(ui, pal, label, self.adv.ext == exts)
                                            .clicked()
                                        {
                                            self.adv.ext = exts.to_string();
                                        }
                                    }
                                });
                            });
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvPath))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.add(
                                theme::text_input(&mut self.adv.path)
                                    .desired_width(430.0)
                                    .hint_text(tr(lang, Msg::AdvPathHint)),
                            );
                            ui.end_row();

                            let size_opts = [
                                ("", tr(lang, Msg::AdvOpAny)),
                                (">", tr(lang, Msg::AdvOpGt)),
                                (">=", tr(lang, Msg::AdvOpGte)),
                                ("<", tr(lang, Msg::AdvOpLt)),
                                ("<=", tr(lang, Msg::AdvOpLte)),
                                ("=", tr(lang, Msg::AdvOpEq)),
                                ("..", tr(lang, Msg::AdvOpRange)),
                            ];
                            let unit_opts = [("b", "B"), ("kb", "KB"), ("mb", "MB"), ("gb", "GB")];

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvOriginalSize))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let cur_op = self.adv.size_op.clone();
                                    if let Some(v) = theme::check_dropdown(
                                        ui,
                                        pal,
                                        "adv_size_op",
                                        96.0,
                                        cur_op.as_str(),
                                        &size_opts,
                                    ) {
                                        if v != cur_op {
                                            self.adv.size_op = v.to_string();
                                        }
                                    }
                                    ui.add_enabled(
                                        !self.adv.size_op.is_empty(),
                                        theme::text_input(&mut self.adv.size_val)
                                            .desired_width(78.0)
                                            .hint_text("0"),
                                    );
                                    let cur_u = self.adv.size_unit.clone();
                                    if let Some(v) = theme::check_dropdown(
                                        ui,
                                        pal,
                                        "adv_size_unit",
                                        68.0,
                                        cur_u.as_str(),
                                        &unit_opts,
                                    ) {
                                        if v != cur_u {
                                            self.adv.size_unit = v.to_string();
                                        }
                                    }
                                    if self.adv.size_op == ".." {
                                        ui.label(RichText::new("~").color(pal.text_subtle));
                                        ui.add(
                                            theme::text_input(&mut self.adv.size_val2)
                                                .desired_width(78.0)
                                                .hint_text("0"),
                                        );
                                        let cur_u2 = self.adv.size_unit2.clone();
                                        if let Some(v) = theme::check_dropdown(
                                            ui,
                                            pal,
                                            "adv_size_unit2",
                                            68.0,
                                            cur_u2.as_str(),
                                            &unit_opts,
                                        ) {
                                            if v != cur_u2 {
                                                self.adv.size_unit2 = v.to_string();
                                            }
                                        }
                                    }
                                });
                            });
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvCompressedSize))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let cur_op = self.adv.pisize_op.clone();
                                    if let Some(v) = theme::check_dropdown(
                                        ui,
                                        pal,
                                        "adv_pisize_op",
                                        96.0,
                                        cur_op.as_str(),
                                        &size_opts,
                                    ) {
                                        if v != cur_op {
                                            self.adv.pisize_op = v.to_string();
                                        }
                                    }
                                    ui.add_enabled(
                                        !self.adv.pisize_op.is_empty(),
                                        theme::text_input(&mut self.adv.pisize_val)
                                            .desired_width(78.0)
                                            .hint_text("0"),
                                    );
                                    let cur_u = self.adv.pisize_unit.clone();
                                    if let Some(v) = theme::check_dropdown(
                                        ui,
                                        pal,
                                        "adv_pisize_unit",
                                        68.0,
                                        cur_u.as_str(),
                                        &unit_opts,
                                    ) {
                                        if v != cur_u {
                                            self.adv.pisize_unit = v.to_string();
                                        }
                                    }
                                    if self.adv.pisize_op == ".." {
                                        ui.label(RichText::new("~").color(pal.text_subtle));
                                        ui.add(
                                            theme::text_input(&mut self.adv.pisize_val2)
                                                .desired_width(78.0)
                                                .hint_text("0"),
                                        );
                                        let cur_u2 = self.adv.pisize_unit2.clone();
                                        if let Some(v) = theme::check_dropdown(
                                            ui,
                                            pal,
                                            "adv_pisize_unit2",
                                            68.0,
                                            cur_u2.as_str(),
                                            &unit_opts,
                                        ) {
                                            if v != cur_u2 {
                                                self.adv.pisize_unit2 = v.to_string();
                                            }
                                        }
                                    }
                                });
                            });
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvDate))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.horizontal_wrapped(|ui| {
                                let date_opts = [
                                    ("", tr(lang, Msg::AdvDateAny)),
                                    ("today", tr(lang, Msg::AdvDateToday)),
                                    ("yesterday", tr(lang, Msg::AdvDateYesterday)),
                                    ("thisweek", tr(lang, Msg::AdvDateThisWeek)),
                                    ("lastweek", tr(lang, Msg::AdvDateLastWeek)),
                                    ("thismonth", tr(lang, Msg::AdvDateThisMonth)),
                                    ("lastmonth", tr(lang, Msg::AdvDateLastMonth)),
                                    ("thisyear", tr(lang, Msg::AdvDateThisYear)),
                                    ("lastyear", tr(lang, Msg::AdvDateLastYear)),
                                    ("custom", tr(lang, Msg::AdvDateCustom)),
                                ];
                                let cur = self.adv.date_mode.clone();
                                if let Some(v) = theme::check_dropdown(
                                    ui,
                                    pal,
                                    "adv_date_mode",
                                    140.0,
                                    cur.as_str(),
                                    &date_opts,
                                ) {
                                    if v != cur {
                                        self.adv.date_mode = v.to_string();
                                    }
                                }
                                if self.adv.date_mode == "custom" {
                                    ui.add(
                                        theme::text_input(&mut self.adv.date_from)
                                            .desired_width(112.0)
                                            .hint_text("YYYY-MM-DD"),
                                    );
                                    ui.label(RichText::new("~").color(pal.text_subtle));
                                    ui.add(
                                        theme::text_input(&mut self.adv.date_to)
                                            .desired_width(112.0)
                                            .hint_text("YYYY-MM-DD"),
                                    );
                                }
                            });
                            ui.end_row();

                            ui.label(
                                RichText::new(tr(lang, Msg::AdvEntryType))
                                    .size(12.5)
                                    .color(label_color),
                            );
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (kind, label) in [
                                        (EntryTypeFilter::All, tr(lang, Msg::AdvTypeAll)),
                                        (
                                            EntryTypeFilter::FilesOnly,
                                            tr(lang, Msg::AdvTypeFilesOnly),
                                        ),
                                        (
                                            EntryTypeFilter::FoldersOnly,
                                            tr(lang, Msg::AdvTypeFoldersOnly),
                                        ),
                                    ] {
                                        if theme::pill(ui, pal, label, self.adv.kind == kind)
                                            .clicked()
                                        {
                                            self.adv.kind = kind;
                                        }
                                    }
                                });
                                ui.add_space(2.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.checkbox(
                                        &mut self.adv.case_sensitive,
                                        tr(lang, Msg::AdvChkCase),
                                    );
                                    ui.checkbox(
                                        &mut self.adv.fullpath,
                                        tr(lang, Msg::AdvChkFullPath),
                                    );
                                    ui.checkbox(&mut self.adv.regex, tr(lang, Msg::AdvChkRegex));
                                });
                            });
                            ui.end_row();
                        });
                });

            ui.add_space(6.0);
            theme::settings_divider(ui, pal);
            ui.horizontal(|ui| {
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::AdvReset))).clicked() {
                    do_reset = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::btn(
                        ui,
                        pal,
                        theme::Btn::new(tr(lang, Msg::AdvApplyClose)).primary(),
                    )
                    .clicked()
                    {
                        do_apply = true;
                    }
                });
            });
        });

        if do_reset {
            self.adv = AdvSearchState::default();
        }
        if do_apply {
            let q = self.build_adv_query();
            self.search_query = q;
            self.sf_size.clear();
            self.sf_date.clear();
            self.filter_type = self.adv.kind;
            self.filter_case_sensitive = self.adv.case_sensitive;
            self.filter_match_path = self.adv.fullpath;
            self.use_regex = self.adv.regex;
            self.search_scope = SearchScope::Archive;
            self.rebuild_filter_and_sort();
            self.adv_search_open = false;
        }
        if do_close {
            self.adv_search_open = false;
        }
    }
}
