use super::*;

fn parse_hash_targets(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(|line| line.trim().trim_matches('"'))
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect()
}

impl HyperZipApp {
    /// Minimal "pick an algorithm → compute one digest" dialog used from the
    /// health strip, so users never have to understand the full hash tool.
    pub(super) fn render_quick_hash_dialog(&mut self, ctx: &Context) {
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let lang = self.config.language;
        let mut close_clicked = false;
        let modal_w = theme::modal_width(ctx, 540.0);
        let target = self
            .current_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        theme::modal_shell(ctx, "hz_dialog_quick_hash", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(
                ui,
                &pal,
                tr(lang, Msg::QuickHashTitle),
                tr(lang, Msg::BtnClose),
            ) {
                close_clicked = true;
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(lang, Msg::QuickHashScope))
                    .small()
                    .color(pal.text_muted),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(&target)
                        .size(11.5)
                        .monospace()
                        .color(pal.text),
                )
                .truncate(),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::QuickHashAlgo))
                        .size(12.0)
                        .color(pal.text_muted),
                );
                let algos = [
                    (HashAlgorithm::Blake3, "BLAKE3"),
                    (HashAlgorithm::Sha256, "SHA-256"),
                    (HashAlgorithm::Sm3, "SM3"),
                    (HashAlgorithm::Crc32, "CRC32"),
                ];
                for (algo, name) in algos {
                    ui.selectable_value(&mut self.qh_algo, algo, name);
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr(lang, Msg::QuickHashHint))
                    .small()
                    .color(pal.text_muted),
            );
            if self.qh_algo == HashAlgorithm::Crc32 {
                ui.label(
                    RichText::new(tr(lang, Msg::QuickHashCrcHint))
                        .small()
                        .color(pal.warn),
                );
            }

            if self.qh_running {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(tr(lang, Msg::QuickHashRunning))
                            .small()
                            .color(pal.text_muted),
                    );
                });
            }
            if let Some(err) = &self.qh_error {
                ui.add_space(8.0);
                ui.label(RichText::new(err).size(11.5).color(pal.danger));
            }
            if let Some(res) = &self.qh_result {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(tr(lang, Msg::QuickHashResult))
                        .size(12.0)
                        .color(pal.text_muted),
                );
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(res).size(12.0).monospace().color(pal.text))
                            .selectable(true),
                    );
                });
            }

            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                let start = theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnQuickHashStart))
                        .primary()
                        .enabled(!self.qh_running && !target.is_empty()),
                );
                if start.clicked() {
                    self.run_quick_hash();
                }
                if let Some(res) = self.qh_result.clone() {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCopy))).clicked() {
                        ui.ctx().copy_text(res);
                    }
                }
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnClose))).clicked() {
                    close_clicked = true;
                }
            });
        });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }

    pub(super) fn render_hash_dialog(&mut self, ctx: &Context) {
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let mut close_clicked = false;
        let modal_w = theme::modal_width(ctx, 920.0);
        let lang = self.config.language;
        theme::modal_shell(ctx, "hz_dialog_hash", &pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(280.0));
            if theme::modal_header(ui, &pal, tr(lang, Msg::HashTitle), tr(lang, Msg::BtnClose)) {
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
                if theme::btn(
                    ui,
                    &pal,
                    theme::Btn::new(tr(lang, Msg::BtnComputeHash)).primary(),
                )
                .clicked()
                {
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
                    (HashAlgorithm::Sm3, "SM3"),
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
                if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnVerifyManifest))).clicked()
                {
                    if let Some(m) = rfd::FileDialog::new().pick_file() {
                        let tx = self.tx.clone();
                        self.busy = true;
                        std::thread::spawn(move || match hash::verify_manifest(&m, None, None) {
                            Ok(rep) => {
                                let _ = tx.send(WorkerMsg::ManifestDone(rep));
                            }
                            Err(e) => {
                                let _ = tx.send(WorkerMsg::Error(e.to_string()));
                            }
                        });
                    }
                }
            });

            if !self.hash_results.is_empty() {
                ui.add_space(8.0);
                ui.strong(
                    tr(lang, Msg::HashResultsCount)
                        .replace("{count}", &self.hash_results.len().to_string()),
                );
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
                        ("SM3", &h.sm3),
                        ("CRC32", &h.crc32),
                    ] {
                        ui.horizontal(|ui| {
                            ui.strong(format!("{label:<8}"));
                            ui.label(RichText::new(val).monospace().size(11.5));
                            if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCopy)).small())
                                .clicked()
                            {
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
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            let sm2_title = match lang {
                Language::ZhCn => "SM2 + SM3 国密签名 / 验签",
                Language::JaJp => "SM2 + SM3 署名 / 検証",
                Language::EnUs => "SM2 + SM3 Signature / Verify",
            };
            egui::CollapsingHeader::new(RichText::new(sm2_title).strong().color(pal.text))
                .default_open(false)
                .show(ui, |ui| {
                    let target_path = parse_hash_targets(&self.hash_target)
                        .into_iter()
                        .next()
                        .or_else(|| self.current_path.clone());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(match lang {
                                Language::ZhCn => "区分标识 (distid):",
                                Language::JaJp => "識別子 (distid):",
                                Language::EnUs => "Dist ID:",
                            })
                            .small()
                            .color(pal.text_muted),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.sm2_dist_id).desired_width(180.0),
                        );
                        if theme::btn(
                            ui,
                            &pal,
                            theme::Btn::new(match lang {
                                Language::ZhCn => "生成密钥对",
                                Language::JaJp => "鍵ペア生成",
                                Language::EnUs => "Generate Keypair",
                            }),
                        )
                        .clicked()
                        {
                            match hyperzip_core::sm2_sign::generate_sm2_keypair(Some(
                                self.sm2_dist_id.trim(),
                            )) {
                                Ok(kp) => {
                                    self.sm2_secret_key = kp.secret_key_hex.to_string();
                                    self.sm2_public_key = kp.public_key_hex;
                                    self.sm2_status = Some((
                                        true,
                                        match lang {
                                            Language::ZhCn => {
                                                "已生成新的 SM2 密钥对，请妥善保存私钥".into()
                                            }
                                            Language::JaJp => {
                                                "新しい SM2 鍵ペアを生成しました".into()
                                            }
                                            Language::EnUs => {
                                                "Generated new SM2 keypair. Store secret key safely."
                                                    .into()
                                            }
                                        },
                                    ));
                                }
                                Err(e) => self.sm2_status = Some((false, e.to_string())),
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Secret Key:").small().color(pal.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.sm2_secret_key)
                                .password(true)
                                .desired_width(340.0)
                                .hint_text("64-char hex"),
                        );
                        if theme::btn(
                            ui,
                            &pal,
                            theme::Btn::new(match lang {
                                Language::ZhCn => "从文件载入",
                                Language::JaJp => "ファイルから読込",
                                Language::EnUs => "Load File",
                            })
                            .small(),
                        )
                        .clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new().pick_file() {
                                match std::fs::read_to_string(&p) {
                                    Ok(s) => self.sm2_secret_key = s.trim().to_string(),
                                    Err(e) => self.sm2_status = Some((false, e.to_string())),
                                }
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Public Key:").small().color(pal.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.sm2_public_key)
                                .desired_width(340.0)
                                .hint_text("SEC1 hex (optional for verify)"),
                        );
                        if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnCopy)).small())
                            .clicked()
                            && !self.sm2_public_key.is_empty()
                        {
                            ui.ctx().copy_text(self.sm2_public_key.clone());
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(".sm2 File:").small().color(pal.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.sm2_sig_path)
                                .desired_width(340.0)
                                .hint_text("<target>.sm2"),
                        );
                        if theme::btn(ui, &pal, theme::Btn::new("...").small()).clicked() {
                            if let Some(p) = rfd::FileDialog::new()
                                .add_filter("SM2 Signature", &["sm2"])
                                .pick_file()
                            {
                                self.sm2_sig_path = p.display().to_string();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let has_target = target_path.is_some();
                        if theme::btn(
                            ui,
                            &pal,
                            theme::Btn::new(match lang {
                                Language::ZhCn => "SM2 签名",
                                Language::JaJp => "SM2 署名",
                                Language::EnUs => "Sign (SM2)",
                            })
                            .primary()
                            .enabled(has_target && !self.sm2_secret_key.trim().is_empty()),
                        )
                        .clicked()
                        {
                            if let Some(ref target) = target_path {
                                let out_path = if self.sm2_sig_path.trim().is_empty() {
                                    let mut s = target.as_os_str().to_os_string();
                                    s.push(".sm2");
                                    PathBuf::from(s)
                                } else {
                                    PathBuf::from(self.sm2_sig_path.trim())
                                };
                                match hyperzip_core::sm2_sign::sign_file_sm2(
                                    target,
                                    self.sm2_secret_key.trim(),
                                    Some(self.sm2_dist_id.trim()),
                                    Some(&out_path),
                                    None,
                                ) {
                                    Ok(env) => {
                                        self.sm2_sig_path = out_path.display().to_string();
                                        self.sm2_public_key = env.public_key_hex;
                                        self.sm2_status = Some((
                                            true,
                                            format!(
                                                "OK -> {} (SM3: {}...)",
                                                out_path.display(),
                                                &env.sm3_digest[..env.sm3_digest.len().min(16)]
                                            ),
                                        ));
                                    }
                                    Err(e) => self.sm2_status = Some((false, e.to_string())),
                                }
                            }
                        }
                        if theme::btn(
                            ui,
                            &pal,
                            theme::Btn::new(match lang {
                                Language::ZhCn => "SM2 验签",
                                Language::JaJp => "SM2 検証",
                                Language::EnUs => "Verify (SM2)",
                            })
                            .enabled(has_target),
                        )
                        .clicked()
                        {
                            if let Some(ref target) = target_path {
                                let sig_path = if self.sm2_sig_path.trim().is_empty() {
                                    let mut s = target.as_os_str().to_os_string();
                                    s.push(".sm2");
                                    PathBuf::from(s)
                                } else {
                                    PathBuf::from(self.sm2_sig_path.trim())
                                };
                                let pk = if self.sm2_public_key.trim().is_empty() {
                                    None
                                } else {
                                    Some(self.sm2_public_key.trim())
                                };
                                match hyperzip_core::sm2_sign::verify_file_sm2(
                                    target,
                                    &sig_path,
                                    pk,
                                    None,
                                ) {
                                    Ok(rep) if rep.ok => {
                                        self.sm2_status = Some((
                                            true,
                                            format!(
                                                "PASSED (SM3: {}...)",
                                                &rep.actual_sm3[..rep.actual_sm3.len().min(16)]
                                            ),
                                        ));
                                    }
                                    Ok(rep) => {
                                        self.sm2_status = Some((
                                            false,
                                            rep.error.unwrap_or_else(|| "Signature mismatch".into()),
                                        ));
                                    }
                                    Err(e) => self.sm2_status = Some((false, e.to_string())),
                                }
                            }
                        }
                    });
                    if let Some((ok, ref msg)) = self.sm2_status {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(msg)
                                .small()
                                .color(if ok { pal.ok } else { pal.danger }),
                        );
                    }
                });
            ui.add_space(6.0);
        });
        if close_clicked {
            self.dialog = ActiveDialog::None;
        }
    }
}
