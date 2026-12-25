//! Background task queue panel UI.
//!
//! Standard-aligned modal (`.hz-modal` #modal-queue): header, queue settings
//! row (max concurrent / speed limit / CPU cores / notify / auto-shutdown),
//! shutdown banner, task list with state chips + progress, and a footer with
//! "clear finished" / "close". The window chrome is encapsulated in
//! [`theme::modal`] so every Lite popup shares the same standard frame.

use crate::app::*;
use crate::ui::i18n::{tr, Msg};
use crate::ui::theme;

impl HyperZipApp {
    /// Render the queue panel window (toggle via the toolbar button).
    /// Only rendered when `queue_panel_open` is true.
    pub(crate) fn render_queue_panel(&mut self, ctx: &Context) {
        if !self.queue_panel_open {
            return;
        }

        let mut cancel_shutdown = false;
        let mut clear_finished = false;
        let mut footer_close = false;
        let mut pending_remove: Option<u64> = None;
        let mut pending_cancel: Option<u64> = None;
        let lang = self.config.language;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);
        let modal_w = theme::modal_width(ctx, 820.0);

        let header_close = theme::modal(
            ctx,
            "hz_dialog_queue",
            &pal,
            tr(lang, Msg::QueueTitle),
            tr(lang, Msg::BtnClose),
            modal_w,
            |ui| {
                // ---- Queue settings row (`.hz-queue-settings`) ----
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.label(
                        RichText::new(tr(lang, Msg::LabelConcurrency))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                    let mut conc = (self.config.queue_max_concurrent as i32).clamp(1, 16);
                    if ui
                        .add_sized(
                            [76.0, 24.0],
                            egui::DragValue::new(&mut conc).range(1..=16).speed(0),
                        )
                        .changed()
                    {
                        self.config.queue_max_concurrent = conc.max(1) as usize;
                        let _ = self.config.save();
                        self.pump_queue();
                    }

                    ui.label(
                        RichText::new(tr(lang, Msg::LabelSpeedLimit))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                    let prev_speed = self.config.queue_speed_limit_mb;
                    let speed_opts = [
                        (0u32, tr(lang, Msg::SpeedLimitNone)),
                        (1u32, "1 MB/s"),
                        (5u32, "5 MB/s"),
                        (10u32, "10 MB/s"),
                        (20u32, "20 MB/s"),
                        (50u32, "50 MB/s"),
                        (100u32, "100 MB/s"),
                        (200u32, "200 MB/s"),
                    ];
                    if let Some(limit) = theme::check_dropdown(
                        ui,
                        &pal,
                        "queue_speed_limit",
                        130.0,
                        self.config.queue_speed_limit_mb,
                        &speed_opts,
                    ) {
                        if limit != prev_speed {
                            self.config.queue_speed_limit_mb = limit;
                            let _ = self.config.save();
                        }
                    }

                    ui.label(
                        RichText::new(tr(lang, Msg::LabelCoreLimit))
                            .size(12.0)
                            .color(pal.text_muted),
                    );
                    let prev_core = self.config.queue_core_mode;
                    let core_opts = [
                        (CoreMode::All, tr(lang, Msg::CoreLimitAll)),
                        (CoreMode::POnly, tr(lang, Msg::CoreLimitPOnly)),
                        (CoreMode::EOnly, tr(lang, Msg::CoreLimitEOnly)),
                    ];
                    if let Some(mode) = theme::check_dropdown(
                        ui,
                        &pal,
                        "queue_core_mode",
                        110.0,
                        self.config.queue_core_mode,
                        &core_opts,
                    ) {
                        if mode != prev_core {
                            self.config.queue_core_mode = mode;
                            let _ = self.config.save();
                        }
                    }

                    if ui
                        .checkbox(
                            &mut self.config.queue_notify_on_done,
                            tr(lang, Msg::CheckboxNotifyDone),
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.config.queue_auto_shutdown_on_done,
                            tr(lang, Msg::CheckboxAutoShutdown),
                        )
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                });

                // ---- Shutdown banner (`.hz-queue-shutdown-banner`) ----
                if self.queue_shutdown_pending {
                    ui.add_space(8.0);
                    egui::Frame::NONE
                        .fill(theme::with_alpha(pal.warn, 0.10))
                        .stroke(egui::Stroke::new(1.0_f32, pal.warn))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .corner_radius(egui::CornerRadius::same(pal.radius))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::AutoShutdownWarn))
                                        .size(12.0)
                                        .color(pal.warn),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if theme::btn(
                                            ui,
                                            &pal,
                                            theme::Btn::new(tr(lang, Msg::BtnCancelShutdown))
                                                .small(),
                                        )
                                        .clicked()
                                        {
                                            cancel_shutdown = true;
                                        }
                                    },
                                );
                            });
                        });
                }

                ui.add_space(10.0);

                // ---- Task list (`.hz-queue-list`, max-height 340) ----
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.queue.is_empty() {
                            ui.add_space(18.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(tr(lang, Msg::QueueEmpty))
                                        .size(12.0)
                                        .color(pal.text_subtle),
                                );
                            });
                            ui.add_space(18.0);
                            return;
                        }

                        for (task_idx, _) in self.queue.iter().enumerate() {
                            let (label, state_str, state_color) = {
                                let task = &self.queue[task_idx];
                                let label = task.op.label(lang);
                                match task.state {
                                    QueueTaskState::Running => (
                                        label,
                                        tr(lang, Msg::QueueStatusRunning).to_string(),
                                        pal.accent,
                                    ),
                                    QueueTaskState::Queued => (
                                        label,
                                        tr(lang, Msg::QueueStatusWaiting).to_string(),
                                        pal.text_muted,
                                    ),
                                    QueueTaskState::Done => {
                                        (label, tr(lang, Msg::QueueStatusDone).to_string(), pal.ok)
                                    }
                                    QueueTaskState::Failed => (
                                        label,
                                        tr(lang, Msg::QueueStatusFailed).to_string(),
                                        pal.danger,
                                    ),
                                    QueueTaskState::Cancelled => (
                                        label,
                                        tr(lang, Msg::QueueStatusCancelled).to_string(),
                                        pal.warn,
                                    ),
                                }
                            };

                            egui::Frame::NONE
                                .stroke(egui::Stroke::new(1.0_f32, pal.border))
                                .corner_radius(egui::CornerRadius::same(pal.radius))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        // Task label takes the remaining width,
                                        // ellipsized like `.hz-queue-task-label`.
                                        let reserve = 260.0;
                                        let label_max = (ui.available_width() - reserve).max(120.0);
                                        let mut job = egui::text::LayoutJob::default();
                                        job.append(
                                            &label,
                                            0.0,
                                            egui::TextFormat {
                                                font_id: egui::FontId::proportional(12.5),
                                                color: pal.text,
                                                ..Default::default()
                                            },
                                        );
                                        job.wrap = egui::text::TextWrapping {
                                            max_rows: 1,
                                            max_width: label_max,
                                            break_anywhere: true,
                                            overflow_character: Some('…'),
                                        };
                                        ui.label(job);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let (
                                                    task_id,
                                                    is_cancellable,
                                                    is_finished,
                                                    result_path,
                                                    is_compress,
                                                ) = {
                                                    let task = &self.queue[task_idx];
                                                    (
                                                        task.id,
                                                        task.state == QueueTaskState::Running
                                                            || task.state == QueueTaskState::Queued,
                                                        task.is_finished(),
                                                        task.result_path.clone(),
                                                        matches!(task.op, QueueOp::Compress { .. }),
                                                    )
                                                };
                                                if is_finished
                                                    && theme::btn(
                                                        ui,
                                                        &pal,
                                                        theme::Btn::new(tr(
                                                            lang,
                                                            Msg::BtnRemoveSmallQueue,
                                                        ))
                                                        .small(),
                                                    )
                                                    .clicked()
                                                {
                                                    pending_remove = Some(task_id);
                                                }
                                                if is_finished
                                                    && result_path.is_some()
                                                    && theme::btn(
                                                        ui,
                                                        &pal,
                                                        theme::Btn::new(tr(
                                                            lang,
                                                            Msg::BtnOpenLocation,
                                                        ))
                                                        .small(),
                                                    )
                                                    .clicked()
                                                {
                                                    if let Some(ref path) = result_path {
                                                        open_in_explorer(path, is_compress);
                                                    }
                                                }
                                                if is_cancellable
                                                    && theme::btn(
                                                        ui,
                                                        &pal,
                                                        theme::Btn::new(tr(
                                                            lang,
                                                            Msg::QueueCancelTask,
                                                        ))
                                                        .small(),
                                                    )
                                                    .clicked()
                                                {
                                                    pending_cancel = Some(task_id);
                                                }
                                                theme::state_chip(
                                                    ui,
                                                    &pal,
                                                    &state_str,
                                                    state_color,
                                                );
                                            },
                                        );
                                    });

                                    let task = &self.queue[task_idx];
                                    if task.state == QueueTaskState::Running {
                                        let percent = task
                                            .progress
                                            .as_ref()
                                            .map(|p| p.percent)
                                            .unwrap_or(0.0)
                                            .clamp(0.0, 100.0);
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::ProgressBar::new(percent / 100.0)
                                                .desired_height(6.0)
                                                .fill(pal.accent)
                                                .corner_radius(egui::CornerRadius::same(
                                                    pal.radius_xs,
                                                )),
                                        );
                                        let mut parts = vec![format!("{percent:.1}%")];
                                        if let Some(ref p) = task.progress {
                                            if p.total_bytes > 0 {
                                                parts.push(format!(
                                                    "{} / {}",
                                                    fmt_bytes(p.processed_bytes),
                                                    fmt_bytes(p.total_bytes)
                                                ));
                                            } else if p.processed_bytes > 0 {
                                                parts.push(fmt_bytes(p.processed_bytes));
                                            }
                                            if p.speed_bytes_per_sec > 1.0 {
                                                parts.push(format!(
                                                    "{}/s",
                                                    fmt_bytes(p.speed_bytes_per_sec as u64)
                                                ));
                                            }
                                            if !p.current_item.is_empty() {
                                                parts.push(p.current_item.clone());
                                            }
                                        }
                                        if let Some(started) = task.started_at {
                                            let secs = started.elapsed().as_secs();
                                            parts.push(format!(
                                                "{:02}:{:02}",
                                                secs / 60,
                                                secs % 60
                                            ));
                                        }
                                        ui.label(
                                            RichText::new(parts.join(" • ")).size(11.0).weak(),
                                        );
                                    } else if let Some(ref msg) = task.result_message {
                                        ui.label(RichText::new(msg).size(11.0).weak());
                                    }
                                });
                            ui.add_space(8.0);
                        }
                    });

                // ---- Footer (`.hz-modal-footer`): clear finished + close ----
                theme::settings_divider(ui, &pal);
                theme::modal_actions(ui, |ui| {
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnClose))).clicked() {
                        footer_close = true;
                    }
                    if theme::btn(ui, &pal, theme::Btn::new(tr(lang, Msg::BtnClearCompleted)))
                        .clicked()
                    {
                        clear_finished = true;
                    }
                });
            },
        );

        if cancel_shutdown {
            self.cancel_pending_shutdown();
        }
        if let Some(id) = pending_cancel {
            self.cancel_task(id);
        }
        if let Some(id) = pending_remove {
            self.remove_task(id);
        }
        if clear_finished {
            self.clear_finished();
        }
        self.queue_panel_open = !(header_close || footer_close);
    }

    /// Summary string shown on the toolbar button so the user always knows
    /// whether the queue has work pending.
    pub(crate) fn queue_toolbar_label(&self) -> String {
        use crate::ui::i18n::tr;
        let lang = self.config.language;
        let running = self
            .queue
            .iter()
            .filter(|t| t.state == QueueTaskState::Running)
            .count();
        let queued = self
            .queue
            .iter()
            .filter(|t| t.state == QueueTaskState::Queued)
            .count();
        if running == 0 && queued == 0 {
            tr(lang, Msg::QueueTitle).to_string()
        } else {
            format!(
                "{} ({} {} / {} {})",
                tr(lang, Msg::QueueTitle),
                running,
                tr(lang, Msg::QueueStatusRunning),
                queued,
                tr(lang, Msg::QueueStatusWaiting),
            )
        }
    }
}
