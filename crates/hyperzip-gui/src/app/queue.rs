//! Background batch task queue.
//!
//! The queue lets the user queue multiple compress / extract operations that run
//! (optionally in parallel) while the main window stays responsive. Each task
//! carries its own [`CancelToken`], runs on a dedicated OS thread, and reports
//! progress / completion / failure back through the main worker channel.
//!
//! Completion side-effects handled here:
//! - Windows Toast notification (when `queue_notify_on_done` is enabled).
//! - Scheduled machine shutdown once the queue drains (when
//!   `queue_auto_shutdown_on_done` is enabled).

use super::*;

/// A queued background operation.
#[derive(Clone)]
pub(crate) enum QueueOp {
    Compress {
        out_path: PathBuf,
        inputs: Vec<PathBuf>,
        opts: CompressOptions,
    },
    Extract {
        archive_path: PathBuf,
        dest: PathBuf,
        /// Full request-level options captured at enqueue time (password / encoding /
        /// conflict policy / security), matching the request-level snapshot semantics.
        opts: ExtractOptions,
    },
}

impl QueueOp {
    /// Short human-readable label used in the queue panel.
    pub fn label(&self, lang: hyperzip_core::config::Language) -> String {
        use crate::ui::i18n::{tr, Msg};
        match self {
            QueueOp::Compress {
                out_path, inputs, ..
            } => {
                let name = out_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| out_path.display().to_string());
                if inputs.len() == 1 {
                    tr(lang, Msg::QueueCompressOne).replace("{name}", &name)
                } else {
                    tr(lang, Msg::QueueCompressMany)
                        .replace("{count}", &inputs.len().to_string())
                        .replace("{name}", &name)
                }
            }
            QueueOp::Extract {
                archive_path, dest, ..
            } => {
                let name = archive_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| archive_path.display().to_string());
                tr(lang, Msg::QueueExtract)
                    .replace("{name}", &name)
                    .replace("{dest}", &dest.display().to_string())
            }
        }
    }
}

/// Lifecycle state of one queued task.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum QueueTaskState {
    /// Waiting for a free worker slot.
    Queued,
    /// Currently executing on its own thread.
    Running,
    /// Completed successfully; `result_message` is a short human summary.
    Done,
    /// Failed; `result_message` carries the error text.
    Failed,
    /// User cancelled before completion.
    Cancelled,
}

/// One entry in the global task queue.
pub(crate) struct QueueTask {
    pub id: u64,
    pub op: QueueOp,
    pub state: QueueTaskState,
    /// Last reported progress (only meaningful while `state == Running`).
    pub progress: Option<ProgressEvent>,
    /// Short human-readable summary produced on completion / failure.
    pub result_message: Option<String>,
    /// Path to reveal on demand (output archive or output folder).
    pub result_path: Option<PathBuf>,
    /// Set to true when the user clicked cancel on this task.
    pub cancel_token: CancelToken,
    /// Timestamp when the task transitioned into `Running`.
    pub started_at: Option<std::time::Instant>,
    /// Timestamp when the task left `Running`.
    pub finished_at: Option<std::time::Instant>,
}

impl QueueTask {
    pub fn is_finished(&self) -> bool {
        matches!(
            self.state,
            QueueTaskState::Done | QueueTaskState::Failed | QueueTaskState::Cancelled
        )
    }
}

/// Message emitted by a queue worker thread back to the GUI.
#[derive(Clone)]
pub(crate) enum QueueWorkerMsg {
    /// Progress tick for one running task.
    Progress { id: u64, event: ProgressEvent },
    /// Task finished successfully.
    Done {
        id: u64,
        message: String,
        result_path: Option<PathBuf>,
    },
    /// Task failed with the given error.
    Failed { id: u64, error: String },
}

impl HyperZipApp {
    pub(crate) fn conflict_policy(&self) -> OverwritePolicy {
        self.config
            .extract_conflict_policy
            .resolve(OverwritePolicy::AutoRename)
    }

    /// Push a new operation onto the queue and immediately schedule as many
    /// queued tasks as allowed by `queue_max_concurrent`.
    pub(crate) fn enqueue(&mut self, op: QueueOp) {
        // 上一轮批次可能已排定自动关机；新任务入队时先撤销，避免还在排队时机器被关机。
        if self.queue_shutdown_pending {
            self.cancel_pending_shutdown();
        }
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        // A new task arrived, so completion side-effects should fire again once the batch drains.
        self.queue_shutdown_fired = false;
        self.queue.push(QueueTask {
            id,
            op,
            state: QueueTaskState::Queued,
            progress: None,
            result_message: None,
            result_path: None,
            cancel_token: CancelToken::new(),
            started_at: None,
            finished_at: None,
        });
        self.pump_queue();
    }

    /// Start queued tasks until `queue_max_concurrent` running tasks are active,
    /// then update toast / shutdown side-effects once the queue drains.
    pub(crate) fn pump_queue(&mut self) {
        let max_concurrent = self.config.queue_max_concurrent.max(1);
        let speed_limit_mb = self.config.queue_speed_limit_mb;
        let core_mode = self.config.queue_core_mode;
        let running = self
            .queue
            .iter()
            .filter(|t| t.state == QueueTaskState::Running)
            .count();
        let mut slots = max_concurrent.saturating_sub(running);

        while slots > 0 {
            let Some(pos) = self
                .queue
                .iter()
                .position(|t| t.state == QueueTaskState::Queued)
            else {
                break;
            };
            let task = &mut self.queue[pos];
            task.state = QueueTaskState::Running;
            task.started_at = Some(std::time::Instant::now());
            spawn_queue_task(
                task,
                &self.queue_tx,
                speed_limit_mb,
                core_mode,
                self.config.language,
            );
            slots -= 1;
        }

        // Queue drained? Fire completion side-effects.
        let all_finished = !self.queue.is_empty() && self.queue.iter().all(|t| t.is_finished());
        if all_finished && !self.queue_shutdown_fired {
            self.queue_shutdown_fired = true;
            self.fire_queue_completion_side_effects();
        }
    }

    /// Send a Windows Toast summarizing the run, and optionally schedule a
    /// machine shutdown now that every task in the queue has finished.
    fn fire_queue_completion_side_effects(&mut self) {
        let total = self.queue.len();
        let ok = self
            .queue
            .iter()
            .filter(|t| t.state == QueueTaskState::Done)
            .count();
        let failed = total - ok;

        if self.config.queue_notify_on_done {
            let lang = self.config.language;
            use crate::ui::i18n::{tr, Msg};
            let title = if failed == 0 {
                tr(lang, Msg::TrayCompletedAll).replace("{count}", &ok.to_string())
            } else {
                tr(lang, Msg::TrayCompletedPartial)
                    .replace("{ok}", &ok.to_string())
                    .replace("{failed}", &failed.to_string())
            };
            let body = self
                .queue
                .iter()
                .filter_map(|t| {
                    t.result_message
                        .as_ref()
                        .map(|_| format!("• {}", t.op.label(lang)))
                })
                .take(5)
                .collect::<Vec<_>>()
                .join("\n");
            let _ = hyperzip_win::toast::show_toast(&title, &body);
        }

        if self.config.queue_auto_shutdown_on_done && hyperzip_win::power::is_supported() {
            // Give the user 30 seconds to abort from the queue panel.
            if hyperzip_win::power::schedule_power_action(
                hyperzip_win::power::PowerAction::Shutdown,
                30,
            )
            .is_ok()
            {
                self.queue_shutdown_pending = true;
            }
            let lang = self.config.language;
            use crate::ui::i18n::{tr, Msg};
            let _ = hyperzip_win::toast::show_toast(
                tr(lang, Msg::ShutdownNotifyTitle),
                tr(lang, Msg::ShutdownNotifyBody),
            );
        }
    }

    /// Cancel one queued task (running tasks get their cancel token signalled;
    /// queued tasks are simply dropped from the queue).
    pub(crate) fn cancel_task(&mut self, id: u64) {
        let Some(pos) = self.queue.iter().position(|t| t.id == id) else {
            return;
        };
        let task = &mut self.queue[pos];
        match task.state {
            QueueTaskState::Running => {
                task.cancel_token.cancel();
            }
            QueueTaskState::Queued => {
                task.state = QueueTaskState::Cancelled;
                task.finished_at = Some(std::time::Instant::now());
                task.result_message = Some(
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::CancelResult)
                        .to_string(),
                );
            }
            _ => {}
        }
        self.pump_queue();
    }

    /// Remove a single finished task from the queue.
    pub(crate) fn remove_task(&mut self, id: u64) {
        self.queue.retain(|t| !(t.id == id && t.is_finished()));
        if self.queue.is_empty() {
            self.queue_shutdown_fired = false;
        }
    }

    /// Remove all finished tasks from the queue (success / failure / cancelled).
    pub(crate) fn clear_finished(&mut self) {
        self.queue.retain(|t| !t.is_finished());
        // If we just cleared the last finished items and there is nothing left,
        // reset the shutdown latch so a future run can re-trigger side effects.
        if self.queue.is_empty() {
            self.queue_shutdown_fired = false;
        }
    }

    /// Cancel any pending auto-shutdown scheduled by a previous queue run.
    pub(crate) fn cancel_pending_shutdown(&mut self) {
        let _ = hyperzip_win::power::cancel_pending_power_action();
        self.queue_shutdown_pending = false;
    }

    /// Drain messages arriving from queue worker threads and update the matching
    /// [`QueueTask`] entries. Called from the main update loop.
    pub(crate) fn poll_queue_messages(&mut self) {
        while let Ok(msg) = self.queue_rx.try_recv() {
            match msg {
                QueueWorkerMsg::Progress { id, event } => {
                    if let Some(task) = self.queue.iter_mut().find(|t| t.id == id) {
                        task.progress = Some(event);
                    }
                }
                QueueWorkerMsg::Done {
                    id,
                    message,
                    result_path,
                } => {
                    if let Some(task) = self.queue.iter_mut().find(|t| t.id == id) {
                        task.state = if task.cancel_token.is_cancelled() {
                            QueueTaskState::Cancelled
                        } else {
                            QueueTaskState::Done
                        };
                        task.result_message = Some(message);
                        task.result_path = result_path;
                        task.finished_at = Some(std::time::Instant::now());
                        task.progress = None;
                    }
                    self.pump_queue();
                }
                QueueWorkerMsg::Failed { id, error } => {
                    if let Some(task) = self.queue.iter_mut().find(|t| t.id == id) {
                        task.state = if task.cancel_token.is_cancelled() {
                            QueueTaskState::Cancelled
                        } else {
                            QueueTaskState::Failed
                        };
                        task.result_message = Some(error.clone());
                        task.finished_at = Some(std::time::Instant::now());
                        task.progress = None;
                    }
                    self.pump_queue();
                }
            }
        }
    }
}

/// Spawn an OS thread that executes `task.op` and reports back through `tx`.
#[allow(clippy::too_many_arguments)]
fn spawn_queue_task(
    task: &QueueTask,
    tx: &Sender<QueueWorkerMsg>,
    speed_limit_mb: u32,
    core_mode: CoreMode,
    lang: hyperzip_core::config::Language,
) {
    let id = task.id;
    let op = task.op.clone();
    let cancel = task.cancel_token.clone();
    let tx_done = tx.clone();
    let tx_prog = tx.clone();
    let limit_bytes_per_sec = (speed_limit_mb as f64) * 1024.0 * 1024.0;
    let started = std::time::Instant::now();
    let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
        if limit_bytes_per_sec > 0.0 && ev.processed_bytes > 0 {
            let expected_secs = (ev.processed_bytes as f64) / limit_bytes_per_sec;
            let elapsed_secs = started.elapsed().as_secs_f64();
            if expected_secs > elapsed_secs {
                let wait = (expected_secs - elapsed_secs).min(0.5);
                if wait > 0.002 {
                    std::thread::sleep(std::time::Duration::from_secs_f64(wait));
                }
            }
        }
        let _ = tx_prog.send(QueueWorkerMsg::Progress { id, event: ev });
    });

    let initial_item = match &op {
        QueueOp::Compress { out_path, .. } => out_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| out_path.display().to_string()),
        QueueOp::Extract { archive_path, .. } => archive_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| archive_path.display().to_string()),
    };
    let _ = tx.send(QueueWorkerMsg::Progress {
        id,
        event: ProgressEvent {
            stage: "prepare".to_string(),
            current_item: initial_item,
            processed_entries: 0,
            total_entries: 0,
            processed_bytes: 0,
            total_bytes: 0,
            speed_bytes_per_sec: 0.0,
            percent: 0.0,
            current_volume: 0,
            total_volumes: 0,
        },
    });

    std::thread::spawn(move || match op {
        QueueOp::Compress {
            out_path,
            inputs,
            mut opts,
        } => {
            opts.core_mode = core_mode;
            match HyperEngine::compress(&out_path, &inputs, &opts, &cancel, Some(&cb)) {
                Ok(rep) => {
                    let result_file = rep
                        .volumes
                        .first()
                        .cloned()
                        .unwrap_or_else(|| rep.output_path.clone());
                    use crate::ui::i18n::{tr, Msg};
                    let msg = tr(lang, Msg::CompressDoneSummary)
                        .replace("{path}", &rep.output_path.display().to_string())
                        .replace("{input}", &fmt_bytes(rep.total_input_bytes))
                        .replace("{output}", &fmt_bytes(rep.archive_bytes))
                        .replace("{ms}", &rep.elapsed_ms.to_string());
                    let _ = tx_done.send(QueueWorkerMsg::Done {
                        id,
                        message: msg,
                        result_path: Some(result_file),
                    });
                }
                Err(e) => {
                    let _ = tx_done.send(QueueWorkerMsg::Failed {
                        id,
                        error: e.to_string(),
                    });
                }
            }
        }
        QueueOp::Extract {
            archive_path,
            dest,
            mut opts,
        } => {
            opts.core_mode = core_mode;
            match HyperEngine::extract(&archive_path, &dest, &opts, &cancel, Some(&cb)) {
                Ok(rep) => {
                    use crate::ui::i18n::{tr, Msg};
                    let msg = tr(lang, Msg::ExtractDoneSummary)
                        .replace("{files}", &rep.extracted_files.to_string())
                        .replace("{dirs}", &rep.extracted_dirs.to_string())
                        .replace("{bytes}", &fmt_bytes(rep.total_bytes))
                        .replace("{dest}", &rep.output_dir.display().to_string());
                    let _ = tx_done.send(QueueWorkerMsg::Done {
                        id,
                        message: msg,
                        result_path: Some(rep.output_dir),
                    });
                }
                Err(e) => {
                    let _ = tx_done.send(QueueWorkerMsg::Failed {
                        id,
                        error: e.to_string(),
                    });
                }
            }
        }
    });
}
