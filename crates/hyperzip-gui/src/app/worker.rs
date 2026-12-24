//! Background worker orchestration, archive operations, filtering/sorting, preview, and drag-out.

use super::*;
use std::collections::HashMap;

/// Normalise an archive-internal path for navigation: `/` separators, no edge slashes.
pub(crate) fn norm_entry_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_string()
}

/// Last path segment (Standard `shortName`).
pub(crate) fn short_name(path: &str) -> &str {
    let p = path.trim_end_matches(['/', '\\']);
    match p.rfind(['/', '\\']) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// True when the entry sits directly inside `dir` (no extra path levels).
fn entry_matches_dir(path: &str, dir: &str) -> bool {
    let p = norm_entry_path(path);
    if dir.is_empty() {
        !p.contains('/')
    } else {
        match p.strip_prefix(dir).and_then(|r| r.strip_prefix('/')) {
            Some(rest) => !rest.is_empty() && !rest.contains('/'),
            None => false,
        }
    }
}

/// True when the entry is at or below `dir`.
fn entry_under_dir(path: &str, dir: &str) -> bool {
    if dir.is_empty() {
        return true;
    }
    let p = norm_entry_path(path);
    p == dir || p.starts_with(&format!("{dir}/"))
}

/// Compression-ratio percentage for sorting (matches Standard `entryRatioValue`).
pub(crate) fn ratio_percent(entry: &ArchiveEntry) -> Option<f32> {
    if entry.is_dir || entry.size == 0 {
        None
    } else {
        Some((1.0 - entry.compressed_size as f32 / entry.size as f32) * 100.0)
    }
}

fn ratio_value(entry: &ArchiveEntry) -> f32 {
    ratio_percent(entry).unwrap_or(f32::NEG_INFINITY)
}

fn type_sort_key(entry: &ArchiveEntry) -> String {
    if entry.is_dir {
        String::new()
    } else {
        let method = entry.method.trim();
        if !method.is_empty() {
            method.to_lowercase()
        } else {
            match entry.path.rsplit_once('.') {
                Some((_, ext)) => ext.to_lowercase(),
                None => String::new(),
            }
        }
    }
}

/// Run the pre-extract risk scan over archive entries (mirrors Standard `inspect_archive_risks`).
pub(crate) fn build_risk_report(entries: &[ArchiveEntry]) -> ArchiveRiskReport {
    let mut flagged: Vec<RiskEntry> = Vec::new();
    for e in entries {
        if e.is_dir {
            continue;
        }
        let rep = hyperzip_core::inspect_entry_risk(&e.path);
        if rep.is_risky() {
            flagged.push(RiskEntry {
                path: e.path.clone(),
                level: rep.level,
                reasons: rep.reasons.clone(),
                summary_zh: rep.summary_zh.clone(),
                summary_en: rep.summary_en.clone(),
            });
        }
    }
    flagged.sort_by(|a, b| {
        let ac = matches!(a.level, hyperzip_core::RiskLevel::Critical);
        let bc = matches!(b.level, hyperzip_core::RiskLevel::Critical);
        bc.cmp(&ac).then_with(|| a.path.cmp(&b.path))
    });
    let critical_count = flagged
        .iter()
        .filter(|r| matches!(r.level, hyperzip_core::RiskLevel::Critical))
        .count();
    let warning_count = flagged.len() - critical_count;
    ArchiveRiskReport {
        critical_count,
        warning_count,
        flagged,
    }
}

fn compare_entries(
    entries: &[ArchiveEntry],
    name_lower: &[String],
    method_keys: Option<&HashMap<usize, String>>,
    sort_col: SortColumn,
    sort_asc: bool,
    a: usize,
    b: usize,
) -> std::cmp::Ordering {
    let ea = &entries[a];
    let eb = &entries[b];
    // Folders always sort before files (Standard `sortEntries`).
    eb.is_dir.cmp(&ea.is_dir).then_with(|| {
        let ord = match sort_col {
            SortColumn::Name => name_lower[a].cmp(&name_lower[b]),
            SortColumn::Size => ea.size.cmp(&eb.size),
            SortColumn::Packed => ea.compressed_size.cmp(&eb.compressed_size),
            SortColumn::Ratio => ratio_value(ea)
                .partial_cmp(&ratio_value(eb))
                .unwrap_or(std::cmp::Ordering::Equal),
            SortColumn::Method => match method_keys {
                Some(keys) => match (keys.get(&a), keys.get(&b)) {
                    (Some(ka), Some(kb)) => ka.cmp(kb),
                    _ => std::cmp::Ordering::Equal,
                },
                None => std::cmp::Ordering::Equal,
            },
        };
        let ord = if sort_asc { ord } else { ord.reverse() };
        ord.then_with(|| ea.path.cmp(&eb.path))
    })
}

fn sort_indices(
    entries: &[ArchiveEntry],
    name_lower: &[String],
    indices: &mut [usize],
    sort_col: SortColumn,
    sort_asc: bool,
    force: bool,
) {
    // Skip expensive full sort when virtual list has > 250k items unless user explicitly re-sorts
    if !force && indices.len() > 250_000 {
        return;
    }
    let method_keys: Option<HashMap<usize, String>> = (sort_col == SortColumn::Method)
        .then(|| indices.iter().map(|&i| (i, type_sort_key(&entries[i]))).collect());
    indices.sort_unstable_by(|&a, &b| {
        compare_entries(
            entries,
            name_lower,
            method_keys.as_ref(),
            sort_col,
            sort_asc,
            a,
            b,
        )
    });
}

/// Filter + sort an archive's entries off the UI thread.
///
/// Uses precomputed lowercase names (`name_lower`) for Name sorting so no `String`
/// allocation happens inside `sort_unstable_by`. Parallelises on large archives.
fn compute_filter_and_sort(
    entries: &[ArchiveEntry],
    name_lower: &[String],
    query: &str,
    opts: FilterOptions,
    scope: SearchScope,
    dir: &str,
    sort_col: SortColumn,
    sort_asc: bool,
    force_sort: bool,
) -> Vec<usize> {
    let filter = CompiledFilter::compile(query, opts);
    let scope_all = scope == SearchScope::Archive;
    let filter_all = matches!(
        filter,
        CompiledFilter::MatchAll {
            entry_type: EntryTypeFilter::All
        }
    );

    let mut indices: Vec<usize> = if scope_all && filter_all {
        (0..entries.len()).collect()
    } else {
        let in_scope = |e: &ArchiveEntry| -> bool {
            scope_all
                || if scope == SearchScope::Folder {
                    entry_matches_dir(&e.path, dir)
                } else {
                    entry_under_dir(&e.path, dir)
                }
        };
        if entries.len() >= 10_000 && filter.is_complex() {
            use rayon::prelude::*;
            (0..entries.len())
                .into_par_iter()
                .filter(|&i| {
                    let e = &entries[i];
                    in_scope(e) && (filter_all || filter.matches(e))
                })
                .collect()
        } else {
            (0..entries.len())
                .filter(|&i| {
                    let e = &entries[i];
                    in_scope(e) && (filter_all || filter.matches(e))
                })
                .collect()
        }
    };

    sort_indices(entries, name_lower, &mut indices, sort_col, sort_asc, force_sort);

    indices
}

/// Precompute lowercase short names once per archive load for O(1) Name sorting.
pub(crate) fn build_name_lower(entries: &[ArchiveEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| short_name(&e.path).to_lowercase())
        .collect()
}

impl HyperZipApp {
    pub(crate) fn open_archive(&mut self, path: PathBuf) {
        self.health_cancel.cancel();
        self.health_scanning = false;
        self.health_report = None;
        self.health_error = None;
        self.current_dir.clear();
        self.risk_report = None;
        self.risk_panel_open = false;
        self.show_search_opts = false;
        self.current_path = Some(path.clone());
        self.rec_target = path.to_string_lossy().into_owned();
        self.hash_target = path.to_string_lossy().into_owned();
        self.config.record_recent(&path);
        let _ = self.config.save();

        self.busy = true;
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyOpening)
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

    fn rebuild_filter_and_sort_inner(&mut self, show_progress: bool, force_sort: bool) {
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

    pub(crate) fn spawn_extract_root_summary(&self, archive_path: PathBuf) {
        let tx = self.tx.clone();
        let enc = self.encoding;
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.vault_auto_try();
        std::thread::spawn(move || {
            let summary = HyperEngine::list(&archive_path, enc, pwd.as_deref(), use_vault)
                .ok()
                .map(|(_, entries)| hyperzip_core::formats::summarize_archive_root(&entries));
            let _ = tx.send(WorkerMsg::ExtractRootSummary(summary));
        });
    }

    pub(crate) fn run_extract(&mut self, dest: PathBuf, smart: bool, only_selected: bool) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };

        let selected_entries = if only_selected && !self.selected_indices.is_empty() {
            self.selected_indices
                .iter()
                .filter_map(|&idx| self.entries.get(idx).map(|e| e.path.clone()))
                .collect()
        } else {
            Vec::new()
        };

        self.run_extract_for(archive_path, dest, smart, selected_entries);
    }

    pub(crate) fn run_extract_for(
        &mut self,
        archive_path: PathBuf,
        dest: PathBuf,
        smart: bool,
        selected_entries: Vec<String>,
    ) {
        if matches!(
            self.config.extract_conflict_policy,
            hyperzip_core::config::ExtractConflictPolicy::Ask
        ) {
            if let Some((count, conflicts)) =
                self.scan_extract_conflicts(&archive_path, &dest, smart, &selected_entries)
            {
                if count > 0 {
                    self.conflict_remember = false;
                    self.pending_conflict = Some(PendingExtractConflict {
                        archive_path,
                        dest,
                        smart,
                        selected_entries,
                        count,
                        conflicts,
                        to_queue: false,
                        extract_opts: None,
                    });
                    self.dialog = ActiveDialog::ExtractConflict;
                    return;
                }
            }
        }
        let overwrite_policy = self.conflict_policy();
        self.spawn_extract_with(
            archive_path,
            dest,
            smart,
            selected_entries,
            overwrite_policy,
        );
    }

    /// Pre-scan the destination for existing files that extraction would overwrite.
    /// Returns `None` when the archive cannot be listed (e.g. password not yet entered).
    pub(crate) fn scan_extract_conflicts(
        &self,
        archive_path: &Path,
        dest: &Path,
        smart: bool,
        selected_entries: &[String],
    ) -> Option<(usize, Vec<String>)> {
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.as_str())
        };
        let (_, entries) =
            HyperEngine::list(archive_path, self.encoding, pwd, self.vault_auto_try()).ok()?;
        let effective_dest = if smart {
            hyperzip_core::formats::resolve_smart_extract_dir(archive_path, dest, &entries).0
        } else {
            dest.to_path_buf()
        };
        let selected: Option<HashSet<String>> = if selected_entries.is_empty() {
            None
        } else {
            Some(selected_entries.iter().cloned().collect())
        };
        let mut count = 0usize;
        let mut conflicts = Vec::new();
        for e in &entries {
            if e.is_dir {
                continue;
            }
            if let Some(set) = selected.as_ref() {
                if !set.contains(&e.path) {
                    continue;
                }
            }
            let Ok(out_path) = hyperzip_core::security::sanitize_archive_path(
                &e.path,
                &effective_dest,
                &self.config.security,
            ) else {
                continue;
            };
            if out_path.exists() {
                count += 1;
                if conflicts.len() < 200 {
                    conflicts.push(e.path.clone());
                }
            }
        }
        Some((count, conflicts))
    }

    pub(crate) fn spawn_extract_with(
        &mut self,
        archive_path: PathBuf,
        dest: PathBuf,
        smart: bool,
        selected_entries: Vec<String>,
        overwrite_policy: OverwritePolicy,
    ) {
        self.spawn_extract_with_bypass(
            archive_path,
            dest,
            smart,
            selected_entries,
            overwrite_policy,
            false,
        );
    }

    /// Run an extraction on a worker thread. When `bypass_security` is set the
    /// compression-ratio / total-size / entry-count limits are lifted so a
    /// deliberately huge archive can still be extracted after user confirmation.
    /// Build [`ExtractOptions`] from the current session state. Shared by the immediate
    /// and queued extraction paths so both capture the same request-level snapshot.
    pub(crate) fn extract_options_for(
        &self,
        smart: bool,
        selected_entries: Vec<String>,
        overwrite_policy: OverwritePolicy,
        bypass_security: bool,
    ) -> ExtractOptions {
        let mut opts = ExtractOptions {
            smart_extract: smart,
            overwrite: true,
            overwrite_policy,
            password: if self.session_password.is_empty() {
                None
            } else {
                Some(self.session_password.clone())
            },
            use_password_vault: self.vault_auto_try(),
            encoding: self.encoding,
            fault_policy: FaultPolicy::default(),
            security: self.config.security.clone(),
            selected_entries,
            threads: None,
            core_mode: self.config.default_core_mode,
        };
        if bypass_security {
            opts.security.max_compression_ratio = f64::INFINITY;
            opts.security.max_total_extracted_bytes = u64::MAX;
            opts.security.max_entry_count = usize::MAX;
        }
        opts
    }

    pub(crate) fn spawn_extract_with_bypass(
        &mut self,
        archive_path: PathBuf,
        dest: PathBuf,
        smart: bool,
        selected_entries: Vec<String>,
        overwrite_policy: OverwritePolicy,
        bypass_security: bool,
    ) {
        let opts = self.extract_options_for(
            smart,
            selected_entries,
            overwrite_policy,
            bypass_security,
        );
        // Remember the request so a security-shield block can offer a bypass retry.
        self.pending_extract_retry = if bypass_security {
            None
        } else {
            Some(PendingExtractRetry {
                archive_path: archive_path.clone(),
                dest: dest.clone(),
                smart,
                selected_entries: opts.selected_entries.clone(),
                overwrite_policy,
            })
        };

        self.busy = true;
        self.status_is_error = false;
        use crate::ui::i18n::{tr, Msg};
        let lang = self.config.language;
        self.busy_label = tr(lang, Msg::BusyExtracting)
            .replace("{dest}", &dest.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let delete_source = self.config.delete_archive_after_extract && opts.selected_entries.is_empty();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::extract(&archive_path, &dest, &opts, &cancel, Some(&cb)) {
                Ok(rep) => {
                    let out_dir = rep.output_dir.clone();
                    let deleted_note = if delete_source && rep.skipped_corrupt.is_empty() {
                        match std::fs::remove_file(&archive_path) {
                            Ok(()) => tr(lang, Msg::ExtractOriginalDeleted),
                            Err(_) => tr(lang, Msg::ExtractOriginalDeleteFailed),
                        }
                    } else {
                        ""
                    };
                    let smart_note = if rep.smart_subfolder_created {
                        tr(lang, Msg::ExtractSmartDir)
                    } else {
                        ""
                    };
                    let msg = tr(lang, Msg::ExtractDone)
                        .replace("{files}", &rep.extracted_files.to_string())
                        .replace("{dirs}", &rep.extracted_dirs.to_string())
                        .replace("{src}", &fmt_bytes(rep.total_bytes))
                        .replace("{dest}", &out_dir.display().to_string())
                        .replace("{ms}", &rep.elapsed_ms.to_string())
                        .replace("{extra1}", smart_note)
                        .replace("{extra2}", deleted_note);
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: msg,
                        result_path: Some(out_dir),
                        reveal_file: false,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    /// Add files/folders to and/or delete entries from the open archive on a worker
    /// thread (async `modify_archive`). `new_comment`
    /// follows the engine semantics: `None` = keep, `Some(None)` = clear, `Some(Some(_))` = replace.
    pub(crate) fn modify_archive_async(
        &mut self,
        archive: PathBuf,
        add_inputs: Vec<PathBuf>,
        delete_paths: Vec<String>,
        new_comment: Option<Option<String>>,
    ) {
        if self.busy {
            return;
        }
        use crate::ui::i18n::{tr, Msg};
        let lang = self.config.language;
        self.busy = true;
        self.status_is_error = false;
        self.busy_label = tr(lang, Msg::BusyModify)
            .replace("{name}", &archive.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let auto_try = self.vault_auto_try();
        let core_mode = self.config.default_core_mode;
        let comment_text = new_comment.map(|c| c.unwrap_or_default());
        std::thread::spawn(move || {
            let mut opts = CompressOptions::default();
            opts.core_mode = core_mode;
            let comment_ref = comment_text
                .as_ref()
                .map(|c| if c.is_empty() { None } else { Some(c.as_str()) });
            match HyperEngine::modify(
                &archive,
                &add_inputs,
                &delete_paths,
                comment_ref,
                &opts,
                pwd.as_deref(),
                auto_try,
                &cancel,
            ) {
                Ok(()) => {
                    let msg = if delete_paths.is_empty() {
                        tr(lang, Msg::ModifyAdded).replace("{count}", &add_inputs.len().to_string())
                    } else {
                        tr(lang, Msg::ModifyDeleted).replace("{count}", &delete_paths.len().to_string())
                    };
                    let _ = tx.send(WorkerMsg::ModifyDone {
                        archive,
                        message: msg,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::ModifyFailed {
                        archive,
                        error: e.to_string(),
                    });
                }
            }
        });
    }

    pub(crate) fn run_compress(&mut self) {
        if self.comp_inputs.is_empty() || self.comp_output.trim().is_empty() {
            self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::SelectInputOutput).to_string();
            self.status_is_error = true;
            return;
        }
        let opts = self.build_compress_options();

        if self.comp_save_to_vault && !self.comp_password.is_empty() {
            if let Ok(mut v) = PasswordVault::open_default() {
                let label = PathBuf::from(self.comp_output.trim())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("archive")
                    .to_string();
                let _ = v.add(label, &self.comp_password);
                self.vault_entries = v.list();
            }
        }

        let out_path = PathBuf::from(self.comp_output.trim());
        let inputs = self.comp_inputs.clone();
        self.dialog = ActiveDialog::None;
        self.run_compress_with(out_path, inputs, opts);
    }

    /// Build the [`CompressOptions`] struct from the current dialog field values.
    fn build_compress_options(&self) -> CompressOptions {
        let split_volume_size = if self.comp_split_mb > 0 {
            Some(self.comp_split_mb as u64 * 1024 * 1024)
        } else {
            None
        };

        CompressOptions {
            format: None,
            preset: self.comp_preset,
            codec: self.comp_codec,
            level: Some(self.comp_level),
            dict_size_mb: Some(self.comp_dict_mb),
            block_size_mb: Some(16),
            smart_store: self.comp_smart_store,
            solid_type_cluster: self.comp_solid_cluster,
            zip_mt_zstd: self.comp_zip_mt_parallel,
            exclude_patterns: self
                .comp_exclude
                .split(|c| c == ',' || c == ';' || c == '\n')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            password: if self.comp_password.is_empty() {
                None
            } else {
                Some(self.comp_password.clone())
            },
            encrypt_headers: self.comp_encrypt_headers,
            comment: if self.comp_comment.is_empty() {
                None
            } else {
                Some(self.comp_comment.clone())
            },
            split_volume_size,
            recovery_percent: if self.comp_recovery_pct > 0 {
                Some(self.comp_recovery_pct)
            } else {
                None
            },
            threads: None,
            core_mode: self.config.default_core_mode,
            privacy_mode: self.comp_privacy_mode,
            delete_sources_after_compress: self.comp_delete_sources,
        }
    }

    /// Enqueue the current compress dialog configuration as a background queue
    /// task (instead of starting it immediately).
    pub(crate) fn enqueue_compress_from_dialog(&mut self) {
        if self.comp_inputs.is_empty() || self.comp_output.trim().is_empty() {
            self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::SelectInputOutput).to_string();
            self.status_is_error = true;
            return;
        }
        let opts = self.build_compress_options();
        let out_path = PathBuf::from(self.comp_output.trim());
        let inputs = self.comp_inputs.clone();
        self.dialog = ActiveDialog::None;
        self.enqueue(QueueOp::Compress {
            out_path,
            inputs,
            opts,
        });
        self.queue_panel_open = true;
    }

    pub(crate) fn run_compress_with(
        &mut self,
        out_path: PathBuf,
        inputs: Vec<PathBuf>,
        opts: CompressOptions,
    ) {
        use crate::ui::i18n::{tr, Msg};
        let lang = self.config.language;
        self.busy = true;
        self.status_is_error = false;
        self.busy_label = tr(lang, Msg::BusyCompressing).replace("{out}", &out_path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            match HyperEngine::compress(&out_path, &inputs, &opts, &cancel, Some(&cb)) {
                Ok(rep) => {
                    let result_file = rep
                        .volumes
                        .first()
                        .cloned()
                        .unwrap_or_else(|| rep.output_path.clone());
                    let msg = tr(lang, Msg::CompressDoneWorker)
                        .replace("{out}", &rep.output_path.display().to_string())
                        .replace("{in}", &fmt_bytes(rep.total_input_bytes))
                        .replace("{out2}", &fmt_bytes(rep.archive_bytes))
                        .replace("{vol}", &rep.volumes.len().to_string())
                        .replace("{ms}", &rep.elapsed_ms.to_string());
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: msg,
                        result_path: Some(result_file),
                        reveal_file: true,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    /// One-click "repack" for read-only container formats (`.rar`, `.cab`, `.ar`, `.deb`,
    /// `.rpm`, `.cpio`, `.lzh`). Extracts the original archive to a temp dir, then re-compresses
    /// it (plus any optional extra files) into a writable `.7z` or `.zip` placed next to the
    /// original. The original read-only archive is preserved; the new writable archive is opened
    /// automatically when done.
    pub(crate) fn run_repack_to(
        &mut self,
        target_format: hyperzip_core::ArchiveFormat,
        extra_inputs: Vec<PathBuf>,
    ) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let ext = match target_format {
            hyperzip_core::ArchiveFormat::SevenZ => "7z",
            hyperzip_core::ArchiveFormat::Zip => "zip",
            _ => "zip",
        };
        let new_path = compute_unique_archive_path(&archive_path, ext);

        let lang = self.config.language;
        let extract_opts = ExtractOptions {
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
        let compress_opts = CompressOptions {
            format: Some(target_format),
            preset: self.comp_preset,
            codec: self.comp_codec,
            level: Some(self.comp_level),
            dict_size_mb: Some(self.repack_dict_mb),
            block_size_mb: Some(16),
            smart_store: self.comp_smart_store,
            solid_type_cluster: self.comp_solid_cluster,
            threads: None,
            core_mode: self.config.default_core_mode,
            ..Default::default()
        };

        self.busy = true;
        self.status_is_error = false;
        self.status_message = crate::ui::i18n::tr(
            self.config.language,
            crate::ui::i18n::Msg::ReadOnlyRepackStarted,
        )
        .to_string();
        self.busy_label = format!(
            "{} -> {}",
            archive_path.display(),
            new_path.display()
        );
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);

        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        let tx_prog = tx.clone();
        let cb: ProgressCallback = Arc::new(move |ev: ProgressEvent| {
            let _ = tx_prog.send(WorkerMsg::Progress(ev));
        });

        std::thread::spawn(move || {
            // 1. Extract original read-only archive into a unique temp directory
            let tmp_root = std::env::temp_dir().join(format!(
                "hyperzip-repack-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            if let Err(e) = HyperEngine::extract(
                &archive_path,
                &tmp_root,
                &extract_opts,
                &cancel,
                Some(&cb),
            ) {
                let _ = std::fs::remove_dir_all(&tmp_root);
                let _ = tx.send(WorkerMsg::Error(e.to_string()));
                return;
            }

            // 2. Build the input list: temp extraction root + any extra dropped files
            let mut inputs: Vec<PathBuf> = Vec::new();
            if tmp_root.exists() {
                inputs.push(tmp_root.clone());
            }
            for p in &extra_inputs {
                if p.exists() {
                    inputs.push(p.clone());
                }
            }
            if inputs.is_empty() {
                let _ = std::fs::remove_dir_all(&tmp_root);
                let _ = tx.send(WorkerMsg::Error(
                    crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ReadOnlyRepackFailed)
                        .to_string(),
                ));
                return;
            }

            // 3. Compress into the new writable archive next to the original
            let result =
                HyperEngine::compress(&new_path, &inputs, &compress_opts, &cancel, Some(&cb));
            // The temporary extraction root is no longer needed either way.
            let _ = std::fs::remove_dir_all(&tmp_root);
            match result {
                Ok(rep) => {
                    let result_file = rep
                        .volumes
                        .first()
                        .cloned()
                        .unwrap_or_else(|| rep.output_path.clone());
                    let _ = tx.send(WorkerMsg::OperationDone {
                        message: format!(
                            "{}: {} ({})",
                            crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ReadOnlyRepackDone),
                            result_file.display(),
                            fmt_bytes(rep.archive_bytes),
                        ),
                        result_path: Some(result_file),
                        reveal_file: true,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    fn par2_matches_current(&self, par2_path: &Path) -> bool {
        let Some(cur) = self.current_path.as_ref() else {
            return false;
        };
        let cur_s = cur.to_string_lossy().to_lowercase();
        let p_s = par2_path.to_string_lossy().to_lowercase();
        p_s.starts_with(&format!("{cur_s}.")) && p_s.ends_with(".par2")
    }

    /// Cancel any in-flight health scan and start a fresh background scan for the open archive.
    pub(crate) fn start_health_scan(&mut self) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        self.health_cancel.cancel();
        self.health_seq = self.health_seq.wrapping_add(1);
        let seq = self.health_seq;
        self.health_report = None;
        self.health_error = None;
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
        std::thread::spawn(move || {
            match hyperzip_core::health::scan_archive_health(
                &archive_path,
                pwd.as_deref(),
                use_vault,
                true,
                &cancel,
                None,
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
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyPar2Create)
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
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyPar2Verify)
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
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyPar2Repair)
            .replace("{path}", &path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        let tx = self.tx.clone();
        let cancel = self.cancel_token.clone();
        std::thread::spawn(move || {
            match par2::repair_par2(&par2_path, None, &cancel, None) {
                Ok(rep) => {
                    let _ = tx.send(WorkerMsg::Par2RepairDone(rep));
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Error(e.to_string()));
                }
            }
        });
    }

    pub(crate) fn run_salvage_repair(&mut self, archive: PathBuf, output_dir: PathBuf) {
        self.busy = true;
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusySalvage)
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
    fn build_diff_options(&self, include_identical: bool) -> DiffOptions {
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
            self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffSelectBoth).to_string();
            return;
        }
        self.busy = true;
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyDiff).to_string();
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Indeterminate);
        self.diff_report = None;
        self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffBusy).to_string();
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
            self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffSelectBoth).to_string();
            return;
        }
        self.busy = true;
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyBuildPatch)
            .replace("{out}", &out_path.display().to_string());
        self.cancel_token = CancelToken::new();
        self.taskbar.set_state(TaskbarState::Normal);
        self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PatchBuilding).to_string();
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
            self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::CopyNoFiles).to_string();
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
            self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ClipboardTempDirFailed)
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
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyClipboardPrepare).to_string();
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
                        crate::ui::i18n::tr(lang, crate::ui::i18n::Msg::ClipboardWriteFailed).replace("{err}", &e.to_string()),
                    ));
                }
            }
        });
    }

    pub(crate) fn paste_clipboard_files(&mut self) {
        match hyperzip_win::clipboard::read_clipboard_files() {
            Ok(paths) => {
                if paths.is_empty() {
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ClipboardNoPaste).to_string();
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
                        self.comp_output =
                            compute_unique_archive_path(first, "zip").to_string_lossy().into_owned();
                    }
                }
                self.dialog = ActiveDialog::Compress;
                self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ClipboardPastedCount)
                    .replace("{count}", &added.to_string());
                self.status_is_error = false;
            }
            Err(e) => {
                self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ClipboardReadFailed)
                    .replace("{err}", &e.to_string());
                self.status_is_error = true;
            }
        }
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
            self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::NeedArchiveForSearch).to_string();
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
        self.busy_label = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::BusyContentSearch)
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
            let mut scanned = 0usize;
            for (idx, entry) in candidates {
                if cancel.is_cancelled() {
                    break;
                }
                scanned += 1;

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

    pub(crate) fn preview_entry(&mut self, ctx: &Context, entry_idx: usize) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let Some(entry) = self.entries.get(entry_idx).cloned() else {
            return;
        };
        if entry.is_dir {
            return;
        }
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let encoding = self.encoding;
        let use_vault = self.vault_auto_try();
        let seq = self.preview_seq.wrapping_add(1);
        self.preview_seq = seq;
        self.preview_entry_idx = Some(entry_idx);
        self.preview_content = None;
        self.preview_mode = None;
        self.preview_loading = true;
        self.show_preview = true;

        let tx = self.tx.clone();
        let entry_for_thread = entry.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let path = entry_for_thread.path.clone();
            let size = entry_for_thread.size;
            let result = HyperEngine::read_entry_bytes(
                &archive_path,
                &entry_for_thread,
                encoding,
                pwd.as_deref(),
                use_vault,
                MAX_PREVIEW_BYTES,
            )
            .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::PreviewLoaded {
                seq,
                entry_idx,
                path,
                size,
                result,
            });
            ctx.request_repaint();
        });
    }

    /// Close the preview modal and cancel any in-flight preview load.
    pub(crate) fn close_preview(&mut self) {
        self.preview_seq = self.preview_seq.wrapping_add(1);
        self.show_preview = false;
        self.preview_loading = false;
        self.preview_content = None;
        self.preview_entry_idx = None;
        self.preview_mode = None;
    }

    /// Return ordered entry indices of all previewable (non-directory) entries currently visible in `filtered_indices`.
    pub(crate) fn previewable_entries_in_view(&self) -> Vec<usize> {
        self.filtered_indices
            .iter()
            .copied()
            .filter(|&idx| self.entries.get(idx).is_some_and(|e| !e.is_dir))
            .collect()
    }

    /// Switch preview to the previous (`delta = -1`) or next (`delta = 1`) file in the archive view,
    /// wrapping around Bandizip-style and syncing table selection. Works for any previewable file
    /// (images, code, text, Markdown, binary hex), not only images.
    pub(crate) fn preview_adjacent_entry(&mut self, ctx: &Context, delta: isize) {
        let entries = self.previewable_entries_in_view();
        if entries.is_empty() {
            return;
        }
        let len = entries.len() as isize;
        let next_pos = match self
            .preview_entry_idx
            .and_then(|cur| entries.iter().position(|&i| i == cur))
        {
            Some(pos) => ((pos as isize + delta).rem_euclid(len)) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    entries.len() - 1
                }
            }
        };
        let target_idx = entries[next_pos];
        self.selected_indices.clear();
        self.selected_indices.insert(target_idx);
        self.last_selected_row = Some(target_idx);
        self.preview_entry(ctx, target_idx);
    }

    pub(crate) fn trigger_virtual_drag_out(&mut self) {
        let Some(archive_path) = self.current_path.clone() else {
            return;
        };
        let selected: Vec<ArchiveEntry> = self
            .selected_indices
            .iter()
            .filter_map(|&idx| self.entries.get(idx).cloned())
            .collect();
        if selected.is_empty() {
            return;
        }
        let drag_items: Vec<VirtualDragItem> = selected
            .iter()
            .map(|e| VirtualDragItem {
                relative_path: e.path.clone(),
                size: e.size,
                is_dir: e.is_dir,
            })
            .collect();
        let enc = self.encoding;
        let pwd = if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        };
        let use_vault = self.vault_auto_try();

        let provider = Arc::new(move |idx: usize| -> Result<Vec<u8>, String> {
            let entry = selected
                .get(idx)
                .ok_or_else(|| "Index out of range".to_string())?;
            HyperEngine::read_entry_bytes(
                &archive_path,
                entry,
                enc,
                pwd.as_deref(),
                use_vault,
                512 * 1024 * 1024,
            )
            .map_err(|e| e.to_string())
        });

        self.drag_out_guard = true;
        match start_virtual_file_drag(drag_items, provider) {
            Ok(true) => {
                self.status_message.clear();
                self.status_is_error = false;
            }
            Ok(false) => {
                self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DragDropCancelled).to_string();
                self.status_is_error = false;
            }
            Err(e) => {
                self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DragDropFailed)
                    .replace("{err}", &e.to_string());
                self.status_is_error = true;
            }
        }
    }

    pub(crate) fn poll_worker_messages(&mut self, ctx: &Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::PreviewLoaded {
                    seq,
                    entry_idx,
                    path,
                    size,
                    result,
                } => {
                    if seq != self.preview_seq {
                        continue;
                    }
                    self.preview_loading = false;
                    self.preview_content = Some(match result {
                        Ok(bytes) => build_preview(ctx, &path, &bytes, size),
                        Err(e) => PreviewContent::Error(e),
                    });
                    self.preview_entry_idx = Some(entry_idx);
                    self.show_preview = true;
                    ctx.request_repaint();
                }
                WorkerMsg::Progress(ev) => {
                    self.taskbar
                        .set_progress(ev.processed_bytes, ev.total_bytes.max(1));
                    self.progress = Some(ev);
                }
                WorkerMsg::ArchiveLoaded {
                    info,
                    entries,
                    name_lower,
                    risk_report,
                } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    // If the user successfully unlocked an encrypted archive with a typed
                    // password and opted to remember it, persist it to the DPAPI vault so
                    // future opens are silent.
                    if info.has_encrypted_entries
                        && self.remember_session_password
                        && !self.session_password.is_empty()
                    {
                        if let Ok(mut v) = PasswordVault::open_default() {
                            let label = info
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("archive")
                                .to_string();
                            let _ = v.add(label, &self.session_password);
                            self.vault_entries = v.list();
                        }
                        self.remember_session_password = false;
                        self.status_message =
                            crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PwdRemembered).to_string();
                    } else {
                        self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ArchiveOpened)
                            .replace("{format}", &info.format.display_name().to_string())
                            .replace("{count}", &entries.len().to_string())
                            .replace("{enc}", &info.detected_encoding.to_string());
                    }
                    self.status_is_error = false;
                    self.archive_info = Some(info);
                    self.entries = entries;
                    self.entry_name_lower = name_lower;
                    self.filtered_indices.clear();
                    self.selected_indices.clear();
                    self.last_selected_row = None;
                    self.drag_select.active = false;
                    self.close_preview();
                    self.current_dir.clear();
                    let open_panel = risk_report.critical_count > 0;
                    self.risk_report = Some(risk_report);
                    self.risk_panel_open = open_panel;
                    self.rebuild_filter_and_sort();
                    if self.config.auto_health_check {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::FilterSortDone { seq, indices } => {
                    if seq == self.filter_seq {
                        self.filtered_indices = indices;
                        self.filter_pending = false;
                        self.filter_progress = false;
                    }
                }
                WorkerMsg::EntriesRedecoded {
                    entries,
                    name_lower,
                    risk_report,
                    detected,
                } => {
                    self.entries = entries;
                    self.entry_name_lower = name_lower;
                    self.selected_indices.clear();
                    self.last_selected_row = None;
                    self.drag_select.active = false;
                    self.close_preview();
                    if let Some(ref mut info) = self.archive_info {
                        info.detected_encoding = detected.clone();
                    }
                    self.risk_report = Some(risk_report);
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::SwitchedEncoding)
                        .replace("{enc}", &detected.to_string())
                        .replace("{count}", &self.entries.len().to_string());
                    self.status_is_error = false;
                    self.rebuild_filter_and_sort();
                }
                WorkerMsg::OperationDone {
                    message,
                    result_path,
                    reveal_file,
                } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    let mut status_msg = message;
                    if self.remember_session_password && !self.session_password.is_empty() {
                        if let Ok(mut v) = PasswordVault::open_default() {
                            let label = self
                                .current_path
                                .as_ref()
                                .or_else(|| {
                                    self.quick_task
                                        .as_ref()
                                        .and_then(|qt| qt.source_paths.first())
                                })
                                .and_then(|p| p.file_name())
                                .and_then(|n| n.to_str())
                                .unwrap_or("archive")
                                .to_string();
                            let _ = v.add(label, &self.session_password);
                            self.vault_entries = v.list();
                            status_msg.push_str(&crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PwdRememberedSuffix));
                        }
                        self.remember_session_password = false;
                    }
                    self.status_message = status_msg;
                    self.status_is_error = false;
                    let mut next_batch: Option<(PathBuf, PathBuf, bool)> = None;
                    if let Some(ref mut qt) = self.quick_task {
                        let is_extract_batch = matches!(
                            qt.kind,
                            QuickTaskKind::SmartExtract
                                | QuickTaskKind::ExtractHere
                                | QuickTaskKind::ExtractToDest
                        ) && qt.source_paths.len() > 1;
                        if is_extract_batch {
                            qt.source_paths.remove(0);
                            let next = qt.source_paths[0].clone();
                            let smart = qt.kind == QuickTaskKind::SmartExtract;
                            let next_dest = if qt.kind == QuickTaskKind::ExtractToDest {
                                qt.dest_path.clone()
                            } else {
                                next.parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .to_path_buf()
                            };
                            qt.dest_path = next_dest.clone();
                            qt.result_path = None;
                            qt.password_needed = false;
                            qt.completed_at = None;
                            next_batch = Some((next, next_dest, smart));
                        } else {
                            qt.result_path = result_path;
                            qt.reveal_file = reveal_file;
                            qt.completed_at = Some(Instant::now());
                            qt.password_needed = false;
                        }
                    }
                    if let Some((next, next_dest, smart)) = next_batch {
                        self.current_path = Some(next.clone());
                        self.run_extract_for(next, next_dest, smart, Vec::new());
                        continue;
                    }
                }
                WorkerMsg::RepairDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::RepairDone)
                        .replace("{ms}", &rep.elapsed_ms.to_string())
                        .replace("{count}", &rep.recovered_entries.to_string())
                        .replace("{detail}", &fmt_bytes(rep.total_recovered_bytes))
                        .replace("{par2}", &rep.used_recovery_record.to_string());
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                    if self.current_path.as_deref() == Some(rep.source_archive.as_path()) {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::ModifyDone { archive, message } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = message;
                    self.status_is_error = false;
                    self.selected_indices.clear();
                    self.last_selected_row = None;
                    self.open_archive(archive);
                }
                WorkerMsg::ModifyFailed { archive, error } => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::Error);
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DeleteFailed)
                        .replace("{err}", &error);
                    self.status_is_error = true;
                    // Keep the archive open so the user can see what happened.
                    self.current_path = Some(archive);
                }
                WorkerMsg::HashDone(h) => {
                    self.hash_results.push(h);
                }
                WorkerMsg::HashBatchDone => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    let n = self.hash_results.len();
                    self.status_message = if n == 1 {
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HashDone).to_string()
                    } else {
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HashDoneCount)
                            .replace("{count}", &n.to_string())
                    };
                    self.status_is_error = false;
                }
                WorkerMsg::HashManifestExported { path, count } => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HashManifestExported)
                        .replace("{path}", &path.display().to_string())
                        .replace("{count}", &count.to_string());
                    self.status_is_error = false;
                }
                WorkerMsg::ExtractRootSummary(summary) => {
                    if let Some(ref mut qt) = self.quick_task {
                        if let Some(ref mut confirm) = qt.confirm_new_folder {
                            confirm.scanning = false;
                            confirm.summary = summary;
                        }
                    }
                }
                WorkerMsg::ManifestDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ManifestDone)
                        .replace("{passed}", &rep.passed.to_string())
                        .replace("{failed}", &rep.failed.to_string());
                    self.status_is_error = rep.failed > 0;
                    self.manifest_report = Some(rep);
                }
                WorkerMsg::Par2CreateDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::Par2Created)
                        .replace("{path}", &rep.index_path.display().to_string())
                        .replace("{src}", &rep.total_slices.to_string())
                        .replace("{recovery}", &rep.recovery_slices.to_string());
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                    if self.par2_matches_current(&rep.index_path) {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::Par2VerifyDone(rep) => {
                    self.busy = false;
                    self.rec_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::Par2VerifyResult)
                        .replace("{complete}", &rep.complete.to_string())
                        .replace("{repairable}", &rep.repairable.to_string())
                        .replace("{done}", &rep.intact_slices.to_string())
                        .replace("{total}", &rep.total_slices.to_string());
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = !rep.complete;
                }
                WorkerMsg::Par2RepairDone(rep) => {
                    self.busy = false;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.rec_status = if rep.already_complete {
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::Par2AllIntact).to_string()
                    } else {
                        crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::Par2RepairDone)
                            .replace("{files}", &rep.repaired_files.to_string())
                            .replace("{shards}", &rep.reconstructed_slices.to_string())
                            .replace("{done}", &rep.verified_files.to_string())
                            .replace("{total}", &rep.total_files.to_string())
                    };
                    self.status_message = self.rec_status.clone();
                    self.status_is_error = false;
                    if self.par2_matches_current(&rep.par2_path) {
                        self.start_health_scan();
                    }
                }
                WorkerMsg::HealthDone { seq, report } => {
                    if seq == self.health_seq {
                        self.health_scanning = false;
                        self.health_error = None;
                        self.health_report = Some(report);
                    }
                }
                WorkerMsg::HealthFailed { seq, error } => {
                    if seq == self.health_seq {
                        self.health_scanning = false;
                        self.health_report = None;
                        self.health_error = Some(error);
                    }
                }
                WorkerMsg::DiffDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffDone)
                        .replace("{added}", &rep.added_count.to_string())
                        .replace("{modified}", &(rep.modified_count + rep.size_changed_count).to_string())
                        .replace("{removed}", &rep.removed_count.to_string())
                        .replace("{unchanged}", &rep.identical_count.to_string());
                    self.status_message = self.diff_status.clone();
                    self.status_is_error = false;
                    self.diff_report = Some(rep);
                }
                WorkerMsg::DiffFailed(err) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DiffFailed)
                        .replace("{err}", &err);
                    self.status_message = self.diff_status.clone();
                    self.status_is_error = true;
                }
                WorkerMsg::PatchDone(rep) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.diff_status = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PatchDone)
                        .replace("{path}", &rep.output_path.display().to_string())
                        .replace("{detail}", &fmt_bytes(rep.archive_bytes))
                        .replace("{count}", &rep.input_files.to_string())
                        .replace("{ms}", &rep.elapsed_ms.to_string());
                    self.status_message = self.diff_status.clone();
                    self.status_is_error = false;
                }
                WorkerMsg::ClipboardCopyDone(count) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::CopiedToClipboard)
                        .replace("{count}", &count.to_string());
                    self.status_is_error = false;
                }
                WorkerMsg::ClipboardCopyFailed(err) => {
                    self.busy = false;
                    self.progress = None;
                    self.taskbar.set_state(TaskbarState::NoProgress);
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ClipboardCopyFailed)
                        .replace("{err}", &err);
                    self.status_is_error = true;
                }
                WorkerMsg::Error(err) => {
                    self.busy = false;
                    self.progress = None;
                    // 与标准版一致：高压缩比 / 解压炸弹等安全拦截时，提供一次性放行重试。
                    let lower_err = err.to_ascii_lowercase();
                    let security_blocked = lower_err.contains("security")
                        || lower_err.contains("bomb")
                        || lower_err.contains("ratio");
                    if security_blocked {
                        if let Some(req) = self.pending_extract_retry.take() {
                            self.taskbar.set_state(TaskbarState::Error);
                            self.confirm_modal = Some(ConfirmState {
                                title: crate::ui::i18n::tr(
                                    self.config.language,
                                    crate::ui::i18n::Msg::SecurityAlertTitle,
                                )
                                .to_string(),
                                message: crate::ui::i18n::tr(
                                    self.config.language,
                                    crate::ui::i18n::Msg::SecurityAlertMessage,
                                )
                                .replace("{err}", &err),
                                action: ConfirmAction::SecurityBypass(Box::new(req)),
                            });
                            self.status_message = crate::ui::i18n::tr(
                                self.config.language,
                                crate::ui::i18n::Msg::OperationError,
                            )
                            .replace("{err}", &err);
                            self.status_is_error = true;
                            continue;
                        }
                    }
                    if self.entries.is_empty() {
                        self.filter_pending = false;
                        self.filter_debounce_deadline = None;
                    }
                    self.taskbar.set_state(TaskbarState::Error);
                    let is_pwd_err = err.to_ascii_lowercase().contains("password");
                    // Detect missing split-volume errors so we can offer the user a chance to
                    // relocate the missing part instead of failing outright.
                    let missing_vol = err
                        .to_ascii_lowercase()
                        .contains("missing split volume")
                        .then(|| {
                            let start = err.find('\'')? + 1;
                            let end = err[start..].find('\'')? + start;
                            let raw = &err[start..end];
                            let name = Path::new(raw)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| raw.to_string());
                            let archive = self.current_path.clone()?;
                            Some((archive, name))
                        })
                        .flatten();
                    if let Some((archive, name)) = missing_vol {
                        self.pending_missing_volume = Some((archive, name));
                        self.dialog = ActiveDialog::MissingVolumeRelocate;
                    } else if let Some(ref mut qt) = self.quick_task {
                        qt.auto_close = false;
                        qt.completed_at = None;
                        if is_pwd_err {
                            qt.password_needed = true;
                            self.password_clip_checked = false;
                            self.password_clip_hint.clear();
                        }
                    } else if is_pwd_err {
                        self.password_clip_checked = false;
                        self.password_clip_hint.clear();
                        // 与标准版一致：解锁弹窗默认勾选「成功后存入密码本」
                        self.remember_session_password = true;
                        self.dialog = ActiveDialog::PasswordPrompt;
                    }
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::OperationError)
                        .replace("{err}", &err);
                    self.status_is_error = true;
                }
                WorkerMsg::ContentSearchProgress { scanned, total } => {
                    self.content_search_scanned = scanned;
                    self.content_search_total = total;
                    // Main loop already requests repaints while `busy` is true.
                }
                WorkerMsg::ContentSearchHit(hit) => {
                    self.content_search_hits.push(hit);
                }
                WorkerMsg::ContentSearchDone => {
                    self.content_search_active = false;
                    self.content_search_done = true;
                    self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::ContentSearchDone)
                        .replace("{hit}", &self.content_search_hits.len().to_string())
                        .replace("{scanned}", &self.content_search_scanned.to_string());
                    self.status_is_error = false;
                }
            }
        }
    }

    pub(crate) fn handle_dropped_files(&mut self, ctx: &Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        // Case 1: user dropped a single archive file -> just open it
        if dropped.len() == 1 && hyperzip_core::ArchiveFormat::detect(&dropped[0]).is_some() {
            self.open_archive(dropped[0].clone());
            return;
        }
        // Case 2: user dropped files onto an already-opened read-only container (e.g. .rar).
        // Instead of silently opening a fresh Compress dialog, show a friendly banner explaining
        // the format is read-only and offer to repack the original with the dropped files merged in.
        let opened_is_readonly = self
            .archive_info
            .as_ref()
            .map(|i| i.format.is_readonly_container())
            .unwrap_or(false);
        if opened_is_readonly {
            self.pending_readonly_drop = Some(dropped);
            return;
        }
        // Case 3: normal behavior -> open Compress dialog with dropped files as inputs
        self.comp_output = compute_unique_archive_path_for_many(&dropped, "zip")
            .to_string_lossy()
            .into_owned();
        self.comp_inputs = dropped;
        self.dialog = ActiveDialog::Compress;
    }

    /// Native picker flow for the missing-volume relocation dialog. Lets the user choose the
    /// missing part, copies it next to the first volume under the expected name, then retries
    /// the originally attempted archive operation.
    pub(crate) fn relocate_missing_volume(&mut self, archive: &Path, missing_name: &str) {
        // Never trust the volume name parsed out of an error string: reject anything
        // that could escape the archive directory (parity with Standard `relocate_missing_volume`).
        let name = missing_name.trim();
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
            || Path::new(name).file_name().and_then(|s| s.to_str()) != Some(name)
        {
            self.pending_missing_volume = None;
            self.status_message = crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::MissingVolumeInvalidName,
            )
            .to_string();
            self.status_is_error = true;
            return;
        }
        let picked = rfd::FileDialog::new()
            .set_title(crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::PickMissingVolumeTitle)
                .replace("{name}", missing_name))
            .pick_file();
        let Some(src) = picked else {
            self.pending_missing_volume = None;
            return;
        };
        let Some(dir) = archive.parent() else {
            self.pending_missing_volume = None;
            return;
        };
        let dst = dir.join(name);
        match std::fs::copy(&src, &dst) {
            Ok(_) => {
                self.pending_missing_volume = None;
                self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::MissingVolumePlaced)
                    .replace("{name}", &dst.display().to_string());
                self.status_is_error = false;
                self.open_archive(archive.to_path_buf());
            }
            Err(e) => {
                self.pending_missing_volume = None;
                self.status_message = crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::MissingVolumeCopyFailed)
                    .replace("{err}", &e.to_string());
                self.status_is_error = true;
            }
        }
    }
}

// Content search helpers live in `hyperzip_core::content_search`.

