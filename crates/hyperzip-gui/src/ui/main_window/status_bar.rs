use super::*;

impl HyperZipApp {
    pub(super) fn render_status_bar(
        &mut self,
        ctx: &Context,
        pal: &theme::Palette,
        lang: Language,
    ) {
        // ======================== STATUS BAR ========================
        let status_resp = egui::TopBottomPanel::bottom("statusbar")
            .frame(
                egui::Frame::side_top_panel(&ctx.style())
                    .fill(pal.surface)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(16, 6)),
            )
            .show(ctx, |ui| {
                ui.set_min_height(36.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(36.0);
                    let core_pills = [
                        (CoreMode::EOnly, tr(lang, Msg::CoreModeEOnly)),
                        (CoreMode::POnly, tr(lang, Msg::CoreModePOnly)),
                        (CoreMode::All, tr(lang, Msg::CoreModeAll)),
                    ];
                    let spacing = ui.spacing().item_spacing.x;
                    let pills_w = core_pills
                        .iter()
                        .map(|(_, label)| theme::pill_size(ui, label).x)
                        .sum::<f32>()
                        + spacing * (core_pills.len().saturating_sub(1) as f32);
                    let left_w = (ui.available_width() - pills_w - spacing).max(0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_max_width(left_w);
                            if self.busy {
                                ui.spinner();
                                if let Some(ref p) = self.progress {
                                    let fraction = (p.percent / 100.0).clamp(0.0, 1.0);
                                    let (track_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(160.0, 7.0),
                                        egui::Sense::hover(),
                                    );
                                    let track_radius = egui::CornerRadius::same(4);
                                    ui.painter()
                                        .rect_filled(track_rect, track_radius, pal.border);
                                    if fraction > 0.0 {
                                        let fill_rect = egui::Rect::from_min_size(
                                            track_rect.min,
                                            egui::vec2(
                                                track_rect.width() * fraction,
                                                track_rect.height(),
                                            ),
                                        );
                                        ui.painter().rect_filled(
                                            fill_rect,
                                            track_radius,
                                            pal.accent,
                                        );
                                    }
                                    let vol_hint = if p.total_volumes > 1 && p.current_volume > 0 {
                                        tr(lang, Msg::VolumeNofM)
                                            .replace("{cur}", &p.current_volume.to_string())
                                            .replace("{total}", &p.total_volumes.to_string())
                                    } else {
                                        String::new()
                                    };
                                    let metrics = format!(
                                        "{:.1}% · {:.1} MB/s{}",
                                        p.percent,
                                        p.speed_bytes_per_sec / (1024.0 * 1024.0),
                                        vol_hint
                                    );
                                    // Fixed-width slot: the sample text changes width as digits
                                    // change, which shifted every following widget.
                                    let (slot, _) = ui.allocate_exact_size(
                                        egui::vec2(190.0, 18.0),
                                        egui::Sense::hover(),
                                    );
                                    let galley = ui.painter().layout_no_wrap(
                                        metrics,
                                        egui::FontId::monospace(10.0),
                                        pal.text_muted,
                                    );
                                    let pos = egui::pos2(
                                        slot.left(),
                                        slot.center().y - galley.size().y * 0.5,
                                    );
                                    ui.painter().with_clip_rect(slot).galley(
                                        pos,
                                        galley,
                                        pal.text_muted,
                                    );
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&self.busy_label).color(pal.text),
                                    )
                                    .truncate(),
                                );
                                if theme::btn(
                                    ui,
                                    pal,
                                    theme::Btn::new(tr(lang, Msg::BtnCancelSmallInline)).small(),
                                )
                                .clicked()
                                {
                                    self.cancel_token.cancel();
                                }
                            } else {
                                let color = if self.status_is_error {
                                    pal.danger
                                } else {
                                    pal.text_muted
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&self.status_message).color(color),
                                    )
                                    .truncate(),
                                );
                            }
                        },
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for (mode, label) in core_pills {
                            let active = self.config.default_core_mode == mode;
                            if theme::pill(ui, pal, label, active)
                                .on_hover_text(tr(lang, Msg::CpuSchedTip))
                                .clicked()
                            {
                                self.config.default_core_mode = mode;
                                let _ = self.config.save();
                            }
                        }
                    });
                });
            });
        // Standard `.hz-status { border-top }`: a single hairline pinned to
        // the very top edge of the status bar.
        let srect = status_resp.response.rect;
        ctx.layer_painter(egui::LayerId::background()).line_segment(
            [
                egui::pos2(srect.left(), srect.top() + 0.5),
                egui::pos2(srect.right(), srect.top() + 0.5),
            ],
            egui::Stroke::new(1.0_f32, pal.border),
        );
    }
}
