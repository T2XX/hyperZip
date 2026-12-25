//! Application construction and eframe event-loop lifecycle.

use super::*;

impl HyperZipApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        launch_action: LaunchAction,
        launch_instant: Instant,
    ) -> Self {
        let config = HyperConfig::load();
        crate::ui::fonts::configure_system_fonts(&cc.egui_ctx);
        let simd = detect_simd();
        let topo = detect_cpu_topology();
        let (tx, rx) = unbounded();
        let (queue_tx, queue_rx) = unbounded();

        let require_hello = config.require_windows_hello_for_vault;
        let vault_entries = if require_hello {
            Vec::new()
        } else {
            PasswordVault::open_default()
                .map(|v| v.list())
                .unwrap_or_default()
        };

        let mut app = Self {
            encoding: config.default_encoding,
            comp_preset: config.default_preset,
            comp_smart_store: config.smart_store_enabled,
            comp_zip_mt_parallel: true,
            comp_solid_cluster: config.solid_type_cluster,
            config,
            simd,
            topo,
            taskbar: TaskbarProgress::new(0),
            current_path: None,
            archive_info: None,
            entries: Arc::new(Vec::new()),
            entry_name_lower: Arc::new(Vec::new()),
            filtered_indices: Vec::new(),
            filter_seq: 0,
            filter_pending: false,
            filter_progress: false,
            filter_debounce_deadline: None,
            search_focus_requested: false,
            content_search_hint_at: None,
            pending_scale_confirm: None,
            selected_indices: HashSet::new(),
            last_selected_row: None,
            drag_out_guard: false,
            drag_select: DragSelectState::default(),
            search_query: String::new(),
            filter_type: EntryTypeFilter::All,
            filter_case_sensitive: false,
            filter_match_path: true,
            use_regex: false,
            show_filter_help: false,
            sort_col: SortColumn::Name,
            sort_asc: true,
            current_dir: String::new(),
            dir_restore: None,
            search_scope: SearchScope::Folder,
            sf_size: String::new(),
            sf_date: String::new(),
            show_search_opts: false,
            menu_advanced_open: false,
            risk_report: None,
            risk_panel_open: false,
            adv_search_open: false,
            adv: AdvSearchState::default(),
            repack_modal_open: false,
            repack_format_7z: false,
            batch_convert_modal: None,
            repack_dict_mb: 32,
            session_password: String::new(),
            show_session_password: false,
            remember_session_password: true,
            password_clip_checked: false,
            password_clip_hint: String::new(),
            content_search_active: false,
            content_query: String::new(),
            content_search_hits: Vec::new(),
            content_search_done: false,
            content_search_scanned: 0,
            content_search_total: 0,
            show_preview: false,
            preview_content: None,
            preview_entry_idx: None,
            preview_mode: None,
            preview_loading: false,
            preview_seq: 0,
            tx,
            rx,
            busy: false,
            busy_label: String::new(),
            progress: None,
            cancel_token: CancelToken::new(),
            status_message: crate::ui::i18n::tr(
                hyperzip_core::config::Language::ZhCn,
                crate::ui::i18n::Msg::StatusReady,
            )
            .to_string(),
            status_is_error: false,
            dialog: ActiveDialog::None,
            settings_tab: SettingsTab::General,
            settings_scroll_reset: true,
            settings_custom_open: false,
            settings_hex_input: String::new(),
            assoc_search: String::new(),
            shell_overrides_snapshot: Vec::new(),
            shell_new_group_for: None,
            comp_inputs: Vec::new(),
            comp_output: String::new(),
            comp_format_idx: 0,
            comp_codec: CodecChoice::Auto,
            comp_level: 9,
            comp_dict_mb: 32,
            comp_password: String::new(),
            comp_show_password: false,
            comp_encrypt_headers: false,
            comp_comment: String::new(),
            comp_exclude: String::new(),
            comp_split_mb: 0,
            comp_recovery_pct: 0,
            comp_privacy_mode: false,
            comp_delete_sources: false,
            comp_save_to_vault: false,
            hash_target: String::new(),
            hash_results: Vec::new(),
            manifest_report: None,
            hash_export_algo: HashAlgorithm::Sha256,
            qh_algo: HashAlgorithm::Blake3,
            qh_running: false,
            qh_result: None,
            qh_error: None,
            sm2_secret_key: String::new(),
            sm2_public_key: String::new(),
            sm2_dist_id: hyperzip_core::sm2_sign::DEFAULT_DIST_ID.to_string(),
            sm2_sig_path: String::new(),
            sm2_status: None,
            rec_target: String::new(),
            rec_redundancy: 10,
            rec_status: String::new(),
            health_report: None,
            health_scanning: false,
            health_stopped: false,
            health_progress: None,
            health_error: None,
            health_seq: 0,
            health_cancel: CancelToken::new(),
            diff_base: String::new(),
            diff_target: String::new(),
            diff_base_password: String::new(),
            diff_target_password: String::new(),
            diff_include_identical: false,
            diff_report: None,
            diff_status: String::new(),
            vault_entries,
            vault_new_label: String::new(),
            vault_new_password: String::new(),
            vault_show_password: false,
            vault_unlocked: !require_hello,
            vault_hello_available: None,
            vault_hello_status: String::new(),
            vault_status: String::new(),
            vault_edit_id: None,
            vault_edit_label: String::new(),
            vault_edit_password: String::new(),
            vault_edit_show: false,
            pending_risk_entry: None,
            pending_readonly_drop: None,
            startup_ms: launch_instant.elapsed().as_secs_f64() * 1000.0,
            quick_task: None,
            pending_missing_volume: None,
            pending_conflict: None,
            conflict_remember: false,
            confirm_modal: None,
            feedback_modal: None,
            prompt_modal: None,
            pending_extract_retry: None,
            queue: Vec::new(),
            next_queue_id: 1,
            queue_tx,
            queue_rx,
            queue_shutdown_fired: false,
            queue_shutdown_pending: false,
            queue_panel_open: false,
            applied_material: None,
            translucent_active: false,
        };

        app.apply_theme(&cc.egui_ctx);
        app.dispatch_launch_action(launch_action);

        app
    }
}

impl eframe::App for HyperZipApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.translucent_active {
            // Native Mica / Acrylic shows through: panels paint their own tinted layers.
            [0.0, 0.0, 0.0, 0.0]
        } else {
            crate::ui::theme::palette(&self.config, self.is_dark(), false)
                .bg
                .to_normalized_gamma_f32()
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.sync_window_material(ctx, frame);
        self.poll_worker_messages(ctx);
        self.poll_queue_messages();

        // Debounced search input: dispatch the background filter/sort once typing settles.
        if let Some(deadline) = self.filter_debounce_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.filter_debounce_deadline = None;
                self.rebuild_filter_and_sort();
            } else {
                ctx.request_repaint_after(deadline - now);
            }
        }
        if let Some(at) = self.content_search_hint_at {
            let elapsed = at.elapsed();
            if elapsed >= std::time::Duration::from_millis(2500) {
                self.content_search_hint_at = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(2500) - elapsed);
            }
        }

        // Keep the UI repainting while any queue task is running so progress bars stay live.
        let queue_busy = self
            .queue
            .iter()
            .any(|t| t.state == QueueTaskState::Running);
        if queue_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }

        // Sync UI scaling (persisted in hyperzip.json) + Ctrl +/-/0 shortcuts
        let mut scale = self.config.ui_scale.clamp(0.75, 1.75);
        let mut scale_changed = false;
        ctx.input(|i| {
            if i.modifiers.ctrl {
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    scale = (scale + 0.1).min(1.75);
                    scale_changed = true;
                } else if i.key_pressed(Key::Minus) {
                    scale = (scale - 0.1).max(0.75);
                    scale_changed = true;
                } else if i.key_pressed(Key::Num0) {
                    scale = 1.0;
                    scale_changed = true;
                }
            }
        });
        if scale_changed {
            self.config.ui_scale = (scale * 20.0).round() / 20.0;
            // 快捷键缩放即时生效，视为已确认，取消待确认的倒计时恢复。
            self.pending_scale_confirm = None;
            let _ = self.config.save();
        }
        if (ctx.zoom_factor() - self.config.ui_scale.clamp(0.75, 1.75)).abs() > 0.005 {
            ctx.set_zoom_factor(self.config.ui_scale.clamp(0.75, 1.75));
        }

        // Compact progress window for Windows Explorer right-click quick actions
        if self.quick_task.is_some() {
            self.render_quick_task_ui(ctx);
            return;
        }

        self.handle_dropped_files(ctx);

        if self.drag_out_guard && !ctx.input(|i| i.pointer.any_down()) {
            self.drag_out_guard = false;
        }

        if self.busy || self.health_scanning || self.filter_pending || self.preview_loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        if !self.busy && self.quick_task.is_none() && !ctx.wants_keyboard_input() {
            let (ctrl_c, ctrl_v, ctrl_a, ctrl_f, ctrl_shift_f, ctrl_k) = ctx.input(|i| {
                let plain_ctrl = i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt;
                (
                    plain_ctrl && i.key_pressed(Key::C),
                    plain_ctrl && i.key_pressed(Key::V),
                    plain_ctrl && i.key_pressed(Key::A),
                    plain_ctrl && i.key_pressed(Key::F),
                    i.modifiers.ctrl
                        && i.modifiers.shift
                        && !i.modifiers.alt
                        && i.key_pressed(Key::F),
                    plain_ctrl && i.key_pressed(Key::K),
                )
            });
            if ctrl_a
                && !self.show_preview
                && self.dialog == ActiveDialog::None
                && self.current_path.is_some()
                && !self.filtered_indices.is_empty()
            {
                self.selected_indices = self.filtered_indices.iter().copied().collect();
                self.last_selected_row = self.filtered_indices.first().copied();
            }
            if ctrl_c
                && !self.show_preview
                && self.dialog == ActiveDialog::None
                && self.current_path.is_some()
                && !self.selected_indices.is_empty()
            {
                self.copy_selected_to_clipboard();
            }
            if ctrl_v
                && !self.show_preview
                && matches!(self.dialog, ActiveDialog::None | ActiveDialog::Compress)
            {
                self.paste_clipboard_files();
            }
            // Phase 3.2: Ctrl+F / Ctrl+Shift+F / Ctrl+K — search scope shortcuts.
            if self.dialog == ActiveDialog::None {
                if ctrl_f {
                    self.search_scope = SearchScope::Folder;
                    self.search_focus_requested = true;
                } else if ctrl_shift_f {
                    self.search_scope = SearchScope::Subfolders;
                    self.search_focus_requested = true;
                } else if ctrl_k {
                    self.search_scope = SearchScope::Archive;
                    self.search_focus_requested = true;
                }
            }
        }

        // Spacebar instant preview shortcut (PRD Section 4.4.2)
        self.render_main_ui(ctx);
    }
}
