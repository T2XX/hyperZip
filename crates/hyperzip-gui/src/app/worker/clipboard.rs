use super::*;

impl HyperZipApp {
    pub(crate) fn copy_selected_to_clipboard(&mut self) {
        let Some(archive) = self.current_path.clone() else {
            return;
        };
        if self.selected_indices.is_empty() {
            return;
        }
        let selected_prefixes: Vec<String> = self
            .selected_indices
            .iter()
            .filter_map(|&idx| self.entries.get(idx))
            .filter(|e| e.is_dir)
            .map(|e| {
                let p = e.path.trim_end_matches('/');
                format!("{p}/")
            })
            .collect();
        let selected_paths: Vec<String> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(idx, e)| {
                !e.is_dir
                    && (self.selected_indices.contains(idx)
                        || selected_prefixes.iter().any(|p| e.path.starts_with(p)))
            })
            .map(|(_, e)| e.path.clone())
            .collect();
        if selected_paths.is_empty() {
            self.status_message =
                crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::CopyNoFiles)
                    .to_string();
            self.status_is_error = true;
            return;
        }

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dest = std::env::temp_dir()
            .join("HyperZip")
            .join("clipboard")
            .join(format!("{}-{}", std::process::id(), stamp));
        if let Err(e) = std::fs::create_dir_all(&dest) {
            self.status_message = crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::ClipboardTempDirFailed,
            )
            .replace("{err}", &e.to_string());
            self.status_is_error = true;
            return;
        }

        let opts = ExtractOptions {
            smart_extract: false,
            overwrite: true,
            overwrite_policy: OverwritePolicy::Overwrite,
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.vault_auto_try(),
            encoding: self.encoding,
            fault_policy: FaultPolicy::SkipCorrupt,
            security: self.config.security.clone(),
            selected_entries: selected_paths,
            threads: None,
            core_mode: self.config.default_core_mode,
        };

        self.busy = true;
        self.busy_label = crate::ui::i18n::tr(
            self.config.language,
            crate::ui::i18n::Msg::BusyClipboardPrepare,
        )
        .to_string();
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let lang = self.config.language;
        std::thread::spawn(move || {
            if let Err(e) = HyperEngine::extract(&archive, &dest, &opts, &cancel, None) {
                let _ = tx.send(WorkerMsg::ClipboardCopyFailed(e.to_string()));
                return;
            }
            let mut real_paths: Vec<PathBuf> = Vec::new();
            let mut stack: Vec<PathBuf> = vec![dest];
            while let Some(dir) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&dir) else {
                    continue;
                };
                for entry in rd.flatten() {
                    let p = entry.path();
                    if let Ok(meta) = entry.metadata() {
                        if meta.is_dir() {
                            stack.push(p);
                        } else if meta.is_file() {
                            real_paths.push(p);
                        }
                    }
                }
            }
            if real_paths.is_empty() {
                let _ = tx.send(WorkerMsg::ClipboardCopyFailed(
                    crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ClipboardNoOutput).to_string(),
                ));
                return;
            }
            match hyperzip_win::clipboard::set_clipboard_files(&real_paths) {
                Ok(()) => {
                    let _ = tx.send(WorkerMsg::ClipboardCopyDone(real_paths.len()));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::ClipboardCopyFailed(
                        crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ClipboardWriteFailed)
                            .replace("{err}", &e.to_string()),
                    ));
                }
            }
        });
    }

    pub(crate) fn paste_clipboard_files(&mut self) {
        match hyperzip_win::clipboard::read_clipboard_files() {
            Ok(paths) => {
                if paths.is_empty() {
                    self.status_message = crate::ui::i18n::tr(
                        self.config.language,
                        crate::ui::i18n::Msg::ClipboardNoPaste,
                    )
                    .to_string();
                    self.status_is_error = false;
                    return;
                }
                let mut added = 0usize;
                for p in paths {
                    if !self.comp_inputs.contains(&p) {
                        self.comp_inputs.push(p);
                        added += 1;
                    }
                }
                if self.comp_output.trim().is_empty() {
                    if let Some(first) = self.comp_inputs.first() {
                        self.comp_output = compute_unique_archive_path(first, "zip")
                            .to_string_lossy()
                            .into_owned();
                    }
                }
                self.dialog = ActiveDialog::Compress;
                self.status_message = crate::ui::i18n::tr(
                    self.config.language,
                    crate::ui::i18n::Msg::ClipboardPastedCount,
                )
                .replace("{count}", &added.to_string());
                self.status_is_error = false;
            }
            Err(e) => {
                self.status_message = crate::ui::i18n::tr(
                    self.config.language,
                    crate::ui::i18n::Msg::ClipboardReadFailed,
                )
                .replace("{err}", &e.to_string());
                self.status_is_error = true;
            }
        }
    }
}
