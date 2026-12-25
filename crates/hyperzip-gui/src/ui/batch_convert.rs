//! Batch format conversion modal (.rar / .zip / .7z ... -> .7z / .tar.zst / .zip).

use crate::app::*;
use crate::ui::i18n::{tr, Msg};
use crate::ui::theme;
use egui::RichText;

impl HyperZipApp {
    pub(super) fn render_batch_convert_modal(&mut self, ctx: &Context, pal: &theme::Palette) {
        if self.batch_convert_modal.is_none() {
            return;
        }
        let lang = self.config.language;
        let modal_w = theme::modal_width(ctx, 560.0);
        let mut start_form: Option<BatchConvertDialogState> = None;
        let mut dismiss = false;
        let mut add_files = false;
        let mut clear_all = false;
        let mut browse_dir = false;
        let mut remove_idx: Option<usize> = None;

        theme::modal_shell(ctx, "hz_dialog_batch_convert", pal, modal_w, |ui| {
            ui.set_min_width((modal_w - 48.0).max(340.0));
            if theme::modal_header(
                ui,
                pal,
                tr(lang, Msg::BatchConvertTitle),
                tr(lang, Msg::BtnClose),
            ) {
                dismiss = true;
            }
            ui.add_space(8.0);

            let Some(form) = self.batch_convert_modal.as_mut() else {
                dismiss = true;
                return;
            };

            ui.label(
                RichText::new(
                    tr(lang, Msg::BatchConvertSources)
                        .replace("{count}", &form.sources.len().to_string()),
                )
                .strong()
                .size(12.5)
                .color(pal.text),
            );
            ui.add_space(4.0);
            egui::Frame::NONE
                .fill(pal.surface)
                .stroke(egui::Stroke::new(1.0_f32, pal.border))
                .corner_radius(egui::CornerRadius::same(pal.radius_xs))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(110.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (idx, p) in form.sources.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(p.display().to_string())
                                            .size(11.5)
                                            .color(pal.text_muted),
                                    )
                                    .on_hover_text(p.display().to_string());
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button("×")
                                                .on_hover_text(tr(lang, Msg::BtnCancel))
                                                .clicked()
                                            {
                                                remove_idx = Some(idx);
                                            }
                                        },
                                    );
                                });
                            }
                        });
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BatchConvertAddFiles)).small(),
                )
                .clicked()
                {
                    add_files = true;
                }
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BatchConvertClear)).small(),
                )
                .clicked()
                {
                    clear_all = true;
                }
            });

            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(lang, Msg::BatchConvertTargetFormat))
                    .size(12.0)
                    .color(pal.text_muted),
            );
            ui.horizontal(|ui| {
                for (fmt, label) in [
                    (hyperzip_core::ArchiveFormat::SevenZ, ".7z"),
                    (hyperzip_core::ArchiveFormat::TarZst, ".tar.zst"),
                    (hyperzip_core::ArchiveFormat::Zip, ".zip"),
                ] {
                    if theme::pill(ui, pal, label, form.target == fmt).clicked() {
                        form.target = fmt;
                    }
                }
            });

            ui.add_space(6.0);
            ui.label(
                RichText::new(tr(lang, Msg::BatchConvertOutputDir))
                    .size(12.0)
                    .color(pal.text_muted),
            );
            ui.horizontal(|ui| {
                ui.add(theme::text_input(&mut form.output_dir).desired_width(f32::INFINITY));
            });
            ui.horizontal(|ui| {
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BatchConvertBrowse)).small(),
                )
                .clicked()
                {
                    browse_dir = true;
                }
            });

            ui.add_space(6.0);
            ui.label(
                RichText::new(tr(lang, Msg::BatchConvertPwdMode))
                    .size(12.0)
                    .color(pal.text_muted),
            );
            ui.horizontal(|ui| {
                for (idx, msg) in [
                    (0usize, Msg::BatchConvertPwdNone),
                    (1usize, Msg::BatchConvertPwdKeep),
                    (2usize, Msg::BatchConvertPwdCustom),
                ] {
                    if theme::pill(ui, pal, tr(lang, msg), form.pwd_mode_idx == idx).clicked() {
                        form.pwd_mode_idx = idx;
                    }
                }
            });
            if !form.target.supports_encryption() {
                ui.colored_label(pal.warn, tr(lang, Msg::BatchConvertPwdTarHint));
            } else if form.pwd_mode_idx == 2 {
                ui.horizontal(|ui| {
                    ui.add(
                        theme::text_input(&mut form.custom_password)
                            .password(!form.show_password)
                            .desired_width(260.0),
                    );
                    ui.toggle_value(&mut form.show_password, tr(lang, Msg::BtnShow));
                });
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::BatchConvertEncoding))
                        .size(12.0)
                        .color(pal.text_muted),
                );
                let enc_opts: Vec<(hyperzip_core::encoding::EncodingChoice, &'static str)> =
                    hyperzip_core::encoding::EncodingChoice::all()
                        .iter()
                        .map(|c| (*c, c.display_name()))
                        .collect();
                if let Some(new_enc) = theme::check_dropdown(
                    ui,
                    pal,
                    "batch_convert_encoding",
                    180.0,
                    form.encoding,
                    &enc_opts,
                ) {
                    form.encoding = new_enc;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, Msg::BatchConvertJobs))
                        .size(12.0)
                        .color(pal.text_muted),
                );
                ui.add(egui::DragValue::new(&mut form.jobs).range(1..=16));
                ui.add_space(16.0);
                ui.label(
                    RichText::new(tr(lang, Msg::BatchConvertPreset))
                        .size(12.0)
                        .color(pal.text_muted),
                );
            });
            ui.horizontal(|ui| {
                for (preset, label) in [
                    (CompressionPreset::Fast, "Fast"),
                    (CompressionPreset::Balanced, "Balanced"),
                    (CompressionPreset::Ultra, "Ultra"),
                ] {
                    if theme::pill(ui, pal, label, form.preset == preset).clicked() {
                        form.preset = preset;
                    }
                }
            });

            ui.add_space(12.0);
            let custom_pwd_empty = form.pwd_mode_idx == 2 && form.custom_password.is_empty();
            let can_start = !form.sources.is_empty() && !custom_pwd_empty && !self.busy;
            theme::modal_actions(ui, |ui| {
                if theme::btn(
                    ui,
                    pal,
                    theme::Btn::new(tr(lang, Msg::BatchConvertStart)).primary(),
                )
                .clicked()
                    && can_start
                {
                    start_form = Some(BatchConvertDialogState {
                        sources: form.sources.clone(),
                        target: form.target,
                        output_dir: form.output_dir.clone(),
                        pwd_mode_idx: form.pwd_mode_idx,
                        custom_password: form.custom_password.clone(),
                        show_password: form.show_password,
                        encoding: form.encoding,
                        jobs: form.jobs,
                        preset: form.preset,
                    });
                }
                if theme::btn(ui, pal, theme::Btn::new(tr(lang, Msg::BtnCancel))).clicked() {
                    dismiss = true;
                }
            });
        });

        if let Some(idx) = remove_idx {
            if let Some(form) = self.batch_convert_modal.as_mut() {
                if idx < form.sources.len() {
                    form.sources.remove(idx);
                }
            }
        }
        if clear_all {
            if let Some(form) = self.batch_convert_modal.as_mut() {
                form.sources.clear();
            }
        }
        if add_files {
            if let Some(files) = rfd::FileDialog::new()
                .add_filter(
                    tr(lang, Msg::CategoryArchivesImages),
                    hyperzip_core::types::ArchiveFormat::open_dialog_extensions(),
                )
                .pick_files()
            {
                if let Some(form) = self.batch_convert_modal.as_mut() {
                    for f in files {
                        if !form.sources.contains(&f) {
                            form.sources.push(f);
                        }
                    }
                }
            }
        }
        if browse_dir {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                if let Some(form) = self.batch_convert_modal.as_mut() {
                    form.output_dir = dir.to_string_lossy().into_owned();
                }
            }
        }
        if dismiss {
            self.batch_convert_modal = None;
            return;
        }
        if let Some(form) = start_form {
            self.batch_convert_modal = None;
            self.run_batch_convert(form);
        }
    }
}
