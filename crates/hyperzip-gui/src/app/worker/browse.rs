use super::*;

impl HyperZipApp {
    pub(crate) fn open_archive(&mut self, path: PathBuf) {
        self.open_archive_restoring(path, None);
    }

    /// Open `path` and, once loaded, navigate back into `restore_dir` when it is
    /// still present (used to keep the current folder after an in-archive modify).
    pub(crate) fn open_archive_restoring(&mut self, path: PathBuf, restore_dir: Option<String>) {
        self.health_cancel.cancel();
        self.health_scanning = false;
        self.health_stopped = false;
        self.health_progress = None;
        self.health_report = None;
        self.health_error = None;
        self.current_dir.clear();
        self.dir_restore = restore_dir;
        self.risk_report = None;
        self.risk_panel_open = false;
        self.show_search_opts = false;
        self.current_path = Some(path.clone());
        self.rec_target = path.to_string_lossy().into_owned();
        self.hash_target = path.to_string_lossy().into_owned();
        self.config.record_recent(&path);
        let _ = self.config.save();

        self.busy = true;
        self.busy_label =
            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyOpening)
                .replace("{path}", &path.display().to_string());
        self.taskbar.set_state(TaskbarState::Indeterminate);

        let tx = self.tx.clone();
        let enc = self.encoding;
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.vault_auto_try();
        self.filter_debounce_deadline = None;
        self.filter_seq = self.filter_seq.wrapping_add(1);
        self.filter_pending = true;
        self.filter_progress = true;

        std::thread::spawn(move || {
            match HyperEngine::list(&path, enc, pwd.as_deref(), use_vault) {
                Ok((info, entries)) => {
                    let entries = Arc::new(entries);
                    let name_lower = Arc::new(build_name_lower(&entries));
                    let risk_report = build_risk_report(&entries);
                    let _ = tx.send(WorkerMsg::ArchiveLoaded {
                        info,
                        entries,
                        name_lower,
                        risk_report,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    /// Queue a debounced filter/sort pass while the user is typing in the search box.
    pub(crate) fn schedule_filter_debounce(&mut self) {
        self.filter_debounce_deadline =
            Some(Instant::now() + std::time::Duration::from_millis(120));
    }

    /// Re-apply the selected encoding on a worker thread, then refresh sort/filter state.
    pub(crate) fn redecode_current_archive(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        let entries = self.entries.clone();
        let enc = self.encoding;
        let tx = self.tx.clone();
        self.filter_debounce_deadline = None;
        self.filter_seq = self.filter_seq.wrapping_add(1);
        self.filter_pending = true;
        self.filter_progress = true;

        std::thread::spawn(move || {
            let mut v = (*entries).clone();
            let detected = redecode_entries(&mut v, enc);
            let v = Arc::new(v);
            let name_lower = Arc::new(build_name_lower(&v));
            let risk_report = build_risk_report(&v);
            let _ = tx.send(WorkerMsg::EntriesRedecoded {
                entries: v,
                name_lower,
                risk_report,
                detected,
            });
        });
    }

    pub(crate) fn rebuild_filter_and_sort(&mut self) {
        self.rebuild_filter_and_sort_inner(true, false);
    }

    /// Re-sort the current view (column header click). Sorting is pure UI
    /// reordering: small/medium lists sort inline for an instant swap and no
    /// loading indicator is ever shown.
    pub(crate) fn resort_current_view(&mut self) {
        const SYNC_SORT_MAX: usize = 100_000;
        if !self.filter_pending
            && self.filter_debounce_deadline.is_none()
            && !self.entries.is_empty()
            && self.filtered_indices.len() <= SYNC_SORT_MAX
        {
            sort_indices(
                &self.entries,
                &self.entry_name_lower,
                &mut self.filtered_indices,
                self.sort_col,
                self.sort_asc,
                true,
            );
            return;
        }
        // Large list or an in-flight filter pass: recompute off-thread, quietly.
        self.rebuild_filter_and_sort_inner(false, true);
    }

    pub(super) fn rebuild_filter_and_sort_inner(&mut self, show_progress: bool, force_sort: bool) {
        self.filter_debounce_deadline = None;
        self.filter_seq = self.filter_seq.wrapping_add(1);
        let seq = self.filter_seq;
        self.filter_pending = true;
        self.filter_progress = show_progress;

        if self.entries.is_empty() {
            self.filtered_indices.clear();
            self.filter_pending = false;
            self.filter_progress = false;
            return;
        }

        // Keep the previous frame's indices visible until the fresh result arrives.
        let raw_query = self.search_query.trim();
        let mut query = raw_query.to_string();
        for extra in [&self.sf_size, &self.sf_date] {
            let extra = extra.trim();
            if !extra.is_empty() {
                if !query.is_empty() {
                    query.push(' ');
                }
                query.push_str(extra);
            }
        }

        let opts = FilterOptions {
            entry_type: self.filter_type,
            case_sensitive: self.filter_case_sensitive,
            match_full_path: self.filter_match_path,
            use_regex: self.use_regex,
        };
        let scope = self.search_scope;
        let dir = self.current_dir.clone();
        let sort_col = self.sort_col;
        let sort_asc = self.sort_asc;
        let entries = self.entries.clone();
        let name_lower = self.entry_name_lower.clone();
        let tx = self.tx.clone();

        std::thread::spawn(move || {
            let indices = compute_filter_and_sort(
                &entries,
                &name_lower,
                &query,
                opts,
                scope,
                &dir,
                sort_col,
                sort_asc,
                force_sort,
            );
            let _ = tx.send(WorkerMsg::FilterSortDone { seq, indices });
        });
    }

    /// Navigate the main table into an archive sub-folder (empty = archive root).
    pub(crate) fn navigate_to_dir(&mut self, dir: &str) {
        self.current_dir = norm_entry_path(dir);
        self.selected_indices.clear();
        self.last_selected_row = None;
        self.drag_select.active = false;
        self.rebuild_filter_and_sort();
    }

    /// Entry indices in the current sorted view (helper for risk panel jump etc.).
    pub(crate) fn queue_active_count(&self) -> usize {
        self.queue
            .iter()
            .filter(|t| matches!(t.state, QueueTaskState::Queued | QueueTaskState::Running))
            .count()
    }
}
