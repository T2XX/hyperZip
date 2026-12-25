use super::*;

impl HyperZipApp {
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
                self.status_message = crate::ui::i18n::tr(
                    self.config.language,
                    crate::ui::i18n::Msg::DragDropCancelled,
                )
                .to_string();
                self.status_is_error = false;
            }
            Err(e) => {
                self.status_message =
                    crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::DragDropFailed)
                        .replace("{err}", &e.to_string());
                self.status_is_error = true;
            }
        }
    }
}
