use super::*;

impl HyperZipApp {
    /// Compute one digest of the currently open archive for the minimal
    /// quick-hash dialog (algorithm picked in the dialog).
    pub(crate) fn run_quick_hash(&mut self) {
        let Some(path) = self.current_path.clone() else {
            return;
        };
        self.qh_running = true;
        self.qh_result = None;
        self.qh_error = None;
        let algo = self.qh_algo;
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(move || {
            match hyperzip_core::hash::compute_file_hashes(&path, Some(&cancel)) {
                Ok(h) => {
                    let digest = match algo {
                        hyperzip_core::hash::HashAlgorithm::Blake3 => h.blake3,
                        hyperzip_core::hash::HashAlgorithm::Sha256 => h.sha256,
                        hyperzip_core::hash::HashAlgorithm::Crc32 => h.crc32,
                        hyperzip_core::hash::HashAlgorithm::Sm3 => h.sm3,
                    };
                    let _ = tx.send(WorkerMsg::QuickHashDone(digest));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::QuickHashFailed(e.to_string()));
                }
            }
        });
    }

    pub(crate) fn run_hash_files(&mut self, targets: Vec<PathBuf>) {
        if targets.is_empty() {
            return;
        }
        self.busy = true;
        self.hash_results.clear();
        self.busy_label = if targets.len() == 1 {
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyHashing)
                .replace("{target}", &targets[0].display().to_string())
        } else {
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyHashingCount)
                .replace("{count}", &targets.len().to_string())
        };
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(move || {
            for target in targets {
                match hash::compute_file_hashes(&target, Some(&cancel)) {
                    Ok(h) => {
                        let _ = tx.send(WorkerMsg::HashDone(h));
                    }
                    Err(e) => {
                        let _ = tx.send(WorkerMsg::Error(e.to_string()));
                        return;
                    }
                }
            }
            let _ = tx.send(WorkerMsg::HashBatchDone);
        });
    }

    /// Start a streaming in-archive content search. Walks the currently loaded entries, reads each
    /// candidate text entry in a bounded chunk (no full extraction), and streams matches back.
    pub(crate) fn run_content_search(&mut self, query: String) {
        let Some(archive_path) = self.current_path.clone() else {
            self.status_message = crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::NeedArchiveForSearch,
            )
            .to_string();
            self.status_is_error = true;
            return;
        };
        if query.trim().is_empty() {
            // Empty keyword: focus the search box and show an inline hint instead of a red error.
            self.search_focus_requested = true;
            self.content_search_hint_at = Some(Instant::now());
            self.status_is_error = false;
            return;
        }

        // Snapshot the candidate entries (index + path) to scan off the UI thread.
        let candidates: Vec<(usize, ArchiveEntry)> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| hyperzip_core::content_search::is_text_candidate(e))
            .map(|(i, e)| (i, e.clone()))
            .collect();

        self.content_search_active = true;
        self.content_search_hits.clear();
        self.content_search_done = false;
        self.content_search_scanned = 0;
        self.content_search_total = candidates.len();
        self.content_query = query.clone();
        self.busy = true;
        self.busy_label = crate::ui::i18n::tr(
            self.config.language,
            crate::ui::i18n::Msg::BusyContentSearch,
        )
        .replace("{query}", &query);
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let enc = self.encoding;
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.vault_auto_try();
        let case_sensitive = self.filter_case_sensitive;

        std::thread::spawn(move || {
            let total_candidates = candidates.len();
            for (scanned_idx, (idx, entry)) in candidates.into_iter().enumerate() {
                if cancel.is_cancelled() {
                    break;
                }
                let scanned = scanned_idx + 1;

                let bytes = match HyperEngine::read_entry_bytes(
                    &archive_path,
                    &entry,
                    enc,
                    pwd.as_deref(),
                    use_vault,
                    hyperzip_core::content_search::CONTENT_SEARCH_MAX_BYTES,
                ) {
                    Ok(b) => b,
                    Err(_) => {
                        // Skip unreadable/encrypted entries quietly.
                        let _ = tx.send(WorkerMsg::ContentSearchProgress {
                            scanned,
                            total: total_candidates,
                        });
                        continue;
                    }
                };

                if let Some((line, snippet)) =
                    hyperzip_core::content_search::search_text_bytes(&bytes, &query, case_sensitive)
                {
                    let hit = ContentHit {
                        entry_index: idx,
                        path: entry.path.clone(),
                        snippet,
                        line,
                    };
                    let _ = tx.send(WorkerMsg::ContentSearchHit(hit));
                }

                let _ = tx.send(WorkerMsg::ContentSearchProgress {
                    scanned,
                    total: total_candidates,
                });
            }
            let _ = tx.send(WorkerMsg::ContentSearchDone);
        });
    }

    /// Abort an in-progress content search.
    pub(crate) fn cancel_content_search(&mut self) {
        self.cancel_token.cancel();
    }
}
