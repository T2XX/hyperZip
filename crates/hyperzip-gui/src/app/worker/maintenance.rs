use super::*;

impl HyperZipApp {
    /// Cancel any in-flight health scan and start a fresh background scan for the open archive.
    ///
    /// Large entries are skipped unless the user opted into verifying them.
    pub(crate) fn start_health_scan(&mut self) {
        let full = self.config.auto_health_check_large_files;
        self.spawn_health_scan(full);
    }

    /// Start a health scan that verifies every entry, including large ones
    /// (used by the explicit "重新校验" action).
    pub(crate) fn start_health_scan_full(&mut self) {
        self.spawn_health_scan(true);
    }

    /// Cancel the running health scan; its worker stops at the next cancel
    /// check and any late result is discarded via the sequence guard.
    pub(crate) fn stop_health_scan(&mut self) {
        self.health_cancel.cancel();
        self.health_seq = self.health_seq.wrapping_add(1);
        self.health_scanning = false;
        self.health_progress = None;
        self.health_report = None;
        self.health_error = None;
        self.health_stopped = true;
    }

    pub(super) fn spawn_health_scan(&mut self, full: bool) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        self.health_cancel.cancel();
        self.health_seq = self.health_seq.wrapping_add(1);
        let seq = self.health_seq;
        self.health_report = None;
        self.health_error = None;
        self.health_stopped = false;
        self.health_progress = None;
        self.health_scanning = true;
        self.health_cancel = CancelToken::new();

        let tx = self.tx.clone();
        let cancel = self.health_cancel.clone();
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.vault_auto_try();
        let (max_entry_bytes, max_total_bytes) = if full {
            (None, None)
        } else {
            (
                Some(hyperzip_core::health::AUTO_SCAN_ENTRY_LIMIT_BYTES),
                Some(hyperzip_core::health::AUTO_SCAN_TOTAL_LIMIT_BYTES),
            )
        };
        let progress_tx = self.tx.clone();
        let progress: hyperzip_core::types::ProgressCallback =
            std::sync::Arc::new(move |ev: hyperzip_core::types::ProgressEvent| {
                let _ = progress_tx.send(WorkerMsg::HealthProgress {
                    seq,
                    processed: ev.processed_entries,
                    total: ev.total_entries,
                });
            });
        std::thread::spawn(move || {
            match hyperzip_core::health::scan_archive_health(
                &archive_path,
                pwd.as_deref(),
                use_vault,
                max_entry_bytes,
                max_total_bytes,
                &cancel,
                Some(&progress),
            ) {
                Ok(report) => {
                    let _ = tx.send(WorkerMsg::HealthDone { seq, report });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::HealthFailed {
                        seq,
                        error: e.to_string(),
                    });
                }
            }
        });
    }

    pub(crate) fn run_par2_create(&mut self, path: PathBuf, pct: u8) {
        if path.as_os_str().is_empty() {
            return;
        }
        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyPar2Create)
                .replace("{path}", &path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(move || {
            let opts = par2::Par2CreateOptions {
                redundancy_percent: pct,
                ..Default::default()
            };
            match par2::create_par2(
                std::slice::from_ref(&path),
                &par2::default_par2_path(&path),
                &opts,
                &cancel,
                None,
            ) {
                Ok(rep) => {
                    let _ = tx.send(WorkerMsg::Par2CreateDone(rep));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    pub(crate) fn run_par2_verify(&mut self, path: PathBuf) {
        if path.as_os_str().is_empty() {
            return;
        }
        let par2_path = par2::default_par2_path(&path);
        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyPar2Verify)
                .replace("{path}", &par2_path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        let tx = self.tx.clone();
        std::thread::spawn(move || match par2::verify_par2(&par2_path) {
            Ok(rep) => {
                let _ = tx.send(WorkerMsg::Par2VerifyDone(rep));
            }
            Err(e) => {
                let _ = tx.send(WorkerMsg::Error(e.to_string()));
            }
        });
    }

    pub(crate) fn run_par2_repair(&mut self, path: PathBuf) {
        if path.as_os_str().is_empty() {
            return;
        }
        let par2_path = par2::default_par2_path(&path);
        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyPar2Repair)
                .replace("{path}", &path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(
            move || match par2::repair_par2(&par2_path, None, &cancel, None) {
                Ok(rep) => {
                    let _ = tx.send(WorkerMsg::Par2RepairDone(rep));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            },
        );
    }

    pub(crate) fn run_salvage_repair(&mut self, archive: PathBuf, output_dir: PathBuf) {
        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusySalvage)
                .replace("{path}", &archive.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let opts = ExtractOptions {
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.vault_auto_try(),
            encoding: self.encoding,
            security: self.config.security.clone(),
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };
        std::thread::spawn(move || {
            match HyperEngine::repair(&archive, &output_dir, &opts, &cancel) {
                Ok(rep) => {
                    let _ = tx.send(WorkerMsg::RepairDone(rep));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    /// Build [`DiffOptions`] honouring the per-archive password fields; empty fields
    /// fall back to the shared session password.
    pub(super) fn build_diff_options(&self, include_identical: bool) -> DiffOptions {
        let pick = |explicit: &str| -> Option<String> {
            if !explicit.trim().is_empty() {
                Some(explicit.trim().to_string())
            } else if !self.session_password.is_empty() {
                Some(self.session_password.clone())
            } else {
                None
            }
        };
        DiffOptions {
            base_password: pick(&self.diff_base_password),
            target_password: pick(&self.diff_target_password),
            use_vault: self.vault_auto_try(),
            encoding: self.encoding,
            include_identical: include_identical && self.diff_include_identical,
        }
    }

    pub(crate) fn run_diff(&mut self) {
        let base = self.diff_base.trim().to_string();
        let target = self.diff_target.trim().to_string();
        if base.is_empty() || target.is_empty() {
            self.diff_status =
                crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffSelectBoth)
                    .to_string();
            return;
        }
        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyDiff).to_string();
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        self.diff_report = None;
        self.diff_status =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffBusy).to_string();
        let tx = self.tx.clone();
        let opts = self.build_diff_options(true);
        std::thread::spawn(move || {
            match hyperzip_core::diff_archives(Path::new(&base), Path::new(&target), &opts) {
                Ok(rep) => {
                    let _ = tx.send(WorkerMsg::DiffDone(rep));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::DiffFailed(e.to_string()));
                }
            }
        });
    }

    pub(crate) fn run_build_patch(&mut self, out_path: PathBuf) {
        let base = self.diff_base.trim().to_string();
        let target = self.diff_target.trim().to_string();
        if base.is_empty() || target.is_empty() {
            self.diff_status =
                crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffSelectBoth)
                    .to_string();
            return;
        }
        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyBuildPatch)
                .replace("{out}", &out_path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);
        self.diff_status =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PatchBuilding)
                .to_string();
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let diff_opts = self.build_diff_options(false);
        let compress_opts = CompressOptions {
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });
        std::thread::spawn(move || {
            match hyperzip_core::build_incremental_patch(
                Path::new(&base),
                Path::new(&target),
                &out_path,
                &diff_opts,
                &compress_opts,
                &cancel,
                Some(&cb),
            ) {
                Ok(rep) => {
                    let _ = tx.send(WorkerMsg::PatchDone(rep));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::DiffFailed(e.to_string()));
                }
            }
        });
    }
}
