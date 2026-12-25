//! Virtual-scrolled archive entry table view supporting 1M+ entries.
//!
//! Columns and metrics follow the shared HyperZip table design.

use crate::app::*;
use crate::ui::i18n::{tr, Msg};
use crate::ui::theme;
use std::collections::HashMap;

fn sort_header(
    ui: &mut Ui,
    pal: &theme::Palette,
    label: &str,
    active: bool,
    asc: bool,
    right: bool,
    fixed_width: Option<f32>,
) -> egui::Response {
    let w = fixed_width.unwrap_or_else(|| ui.available_width().max(20.0));
    let h = ui.available_height().max(24.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, egui::CornerRadius::same(pal.radius_xs), pal.wash);
    }
    let color = if active {
        pal.accent
    } else if hovered {
        pal.text
    } else {
        pal.text_muted
    };
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let label_galley = painter.layout_no_wrap(label.to_string(), font, color);
    let arrow_str = if active {
        if asc {
            "▲"
        } else {
            "▼"
        }
    } else {
        "⇅"
    };
    let arrow_color = if active {
        pal.accent
    } else {
        theme::with_alpha(color, 0.35)
    };
    let arrow_galley = painter.layout_no_wrap(
        arrow_str.to_string(),
        egui::FontId::new(10.0, egui::FontFamily::Proportional),
        arrow_color,
    );
    let total_w = label_galley.size().x + 4.0 + arrow_galley.size().x;
    let x = if right {
        rect.right() - 12.0 - total_w
    } else {
        rect.left() + 12.0
    };
    let cy = rect.center().y;
    painter.galley(
        egui::pos2(x, cy - label_galley.size().y / 2.0),
        label_galley.clone(),
        color,
    );
    painter.galley(
        egui::pos2(
            x + label_galley.size().x + 4.0,
            cy - arrow_galley.size().y / 2.0 + 0.5,
        ),
        arrow_galley,
        arrow_color,
    );
    resp
}

fn right_cell(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(10.0);
        ui.add(egui::Label::new(RichText::new(text).monospace().size(11.0).color(color)).truncate())
    })
    .inner
}

/// 拖选时的边缘自动滚动：指针靠近表格视口上下边缘时返回本帧应滚动的
/// 内容位移（正值 = 内容下移 = 向上滚动）。
fn drag_autoscroll_delta(body_rect: egui::Rect, pos: egui::Pos2, dt: f32) -> Option<f32> {
    if !body_rect.x_range().contains(pos.x) {
        return None;
    }
    let zone = (body_rect.height() * 0.12).clamp(16.0, 44.0);
    let max_speed = 1600.0; // pt/s
    let dt = dt.clamp(0.0, 0.05);
    let factor = if pos.y < body_rect.top() + zone {
        ((body_rect.top() + zone - pos.y) / zone).clamp(0.0, 1.0)
    } else if pos.y > body_rect.bottom() - zone {
        -((pos.y - (body_rect.bottom() - zone)) / zone).clamp(0.0, 1.0)
    } else {
        return None;
    };
    Some(factor * max_speed * dt)
}

impl HyperZipApp {
    /// 当前指针位置对应的行号（浮点，按内容坐标）。
    fn drag_row_at(&self, screen_y: f32) -> f32 {
        let ds = &self.drag_select;
        ds.row0_vis as f32 + (screen_y - ds.row0_top) / ds.row_step
    }

    fn drag_box_rows(&self) -> Vec<usize> {
        let ds = &self.drag_select;
        if ds.total_rows == 0 || ds.row_step <= 0.5 {
            return Vec::new();
        }
        // 锚点按行号保存，滚轮滚动时选区跟随内容，不会因为视口移动而丢失。
        let anchor = ds.anchor_row;
        let cursor = self.drag_row_at(ds.current.y);
        let (top, bottom) = if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        };
        let row_frac = (ds.row_height / ds.row_step).max(0.0);
        let first = (top - row_frac).ceil().max(0.0);
        let last = bottom.floor();
        if last < 0.0 {
            return Vec::new();
        }
        let end = (last as usize)
            .min(ds.total_rows.saturating_sub(1))
            .min(self.filtered_indices.len().saturating_sub(1));
        let mut rows = Vec::new();
        for vis_idx in first as usize..=end {
            if let Some(&entry_idx) = self.filtered_indices.get(vis_idx) {
                rows.push(entry_idx);
            }
        }
        rows
    }

    fn apply_drag_box(&mut self) {
        let in_box = self.drag_box_rows();
        if self.drag_select.flip_mode {
            let mut next = self.drag_select.snapshot.clone();
            for idx in in_box {
                if !next.remove(&idx) {
                    next.insert(idx);
                }
            }
            self.selected_indices = next;
        } else {
            self.selected_indices = in_box.into_iter().collect();
        }
    }

    fn begin_drag_select(&mut self, ctx: &Context, flip_mode: bool) {
        let (origin, latest) = ctx.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos()));
        let start = origin.or(latest).unwrap_or_default();
        let current = latest.unwrap_or(start);
        let snapshot = self.selected_indices.clone();
        let anchor_row = if self.drag_select.row_step > 0.5 && self.drag_select.total_rows > 0 {
            self.drag_row_at(start.y)
        } else {
            0.0
        };
        self.drag_select.active = true;
        self.drag_select.start = start;
        self.drag_select.current = current;
        self.drag_select.anchor_row = anchor_row;
        self.drag_select.flip_mode = flip_mode;
        self.drag_select.snapshot = snapshot;
        self.apply_drag_box();
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        ctx.request_repaint();
    }

    fn finish_drag_select(&mut self) {
        if !self.drag_select.active {
            return;
        }
        self.drag_select.active = false;
        self.last_selected_row = self
            .filtered_indices
            .iter()
            .rev()
            .find(|idx| self.selected_indices.contains(idx))
            .copied();
    }

    fn tick_drag_select(&mut self, ctx: &Context) {
        if !self.drag_select.active {
            return;
        }
        let (latest, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        if let Some(pos) = latest {
            self.drag_select.current = pos;
        }
        if !down {
            // 用松开时的位置再算一次，避免最后一帧的位移被丢掉。
            self.apply_drag_box();
            self.finish_drag_select();
            return;
        }
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        ctx.request_repaint();
    }

    pub(crate) fn render_virtual_entry_table(&mut self, ctx: &Context, ui: &mut Ui) {
        let lang = self.config.language;
        self.tick_drag_select(ctx);
        let mut preview_req: Option<usize> = None;
        let mut risk_confirm_req: Option<(usize, hyperzip_core::FileRiskReport)> = None;
        let mut sort_toggle: Option<SortColumn> = None;
        let mut dir_nav_req: Option<String> = None;
        let mut drag_out_req = false;
        let mut drag_select_start: Option<bool> = None;
        let mut ctx_copy_req = false;
        let mut ctx_delete_req = false;
        let mut ctx_extract_req = false;
        let mut ctx_reveal_req = false;
        let mut ctx_rename_req = false;
        let mut ctx_move_req = false;
        let mut bg_clicked = false;
        let mut bg_drag_started = false;
        let mut first_row_geom: Option<(usize, f32)> = None;
        let mut body_rect_captured: Option<egui::Rect> = None;
        let mut spacing_y = 0.0f32;
        let pal = theme::palette(&self.config, self.is_dark(), self.translucent_active);

        // If the user opted to silently bypass risk confirmations this session, we skip
        // the strong-risk confirmation dialog and preview directly.
        let skip_risk_confirm = self.config.security.silent_risk_confirm;

        let risk_map: HashMap<String, (hyperzip_core::RiskLevel, String)> = self
            .risk_report
            .as_ref()
            .map(|rep| {
                rep.flagged
                    .iter()
                    .filter(|r| {
                        hyperzip_core::is_risk_visible(r.level, &r.reasons, &self.config.security)
                    })
                    .map(|r| {
                        (
                            r.path.clone(),
                            (r.level, r.summary(self.config.language).to_string()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        let total_rows = self.filtered_indices.len();
        let row_height = theme::row_height(&self.config);
        let header_height = 36.0;

        let mut type_filter_changed = false;
        let prev_type = self.filter_type;

        {
            let avail_width = ui.available_width();
            let width_key = ui.make_persistent_id("virtual_entry_table_avail_width");
            let prev_width = ui.ctx().data(|d| d.get_temp::<f32>(width_key));
            let ctx = ui.ctx().clone();
            let table = TableBuilder::new(ui)
                .striped(false)
                .resizable(true)
                .auto_shrink([false, false])
                // 表格视口必须跟随剩余可用高度收缩：egui_extras 默认
                // min_scrolled_height = 200，页面变矮（窗口缩小/顶部换行）后
                // 滚动区仍按 200pt 占位，超出部分被面板裁剪且无法滚动。
                .min_scrolled_height(0.0)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .drag_to_scroll(false)
                // 列宽必须能装进最小窗口（800pt 窗口 → 表格可用宽度约 750pt）：
                //   name(余量,≥180) + 96 + 96 + 80 + 200(类型) + 间距 ≈ 750pt。
                // clip(true) 让单元格内容不再把列宽撑大（此前内容会抬高列的
                // 最小宽度，窗口缩小后总宽超出可用空间，表格溢出卡片、右侧
                // 边框和滚动条被挤出可视区域）。
                .column(Column::remainder().at_least(180.0).clip(true))
                .column(Column::initial(96.0).at_least(64.0).clip(true))
                .column(Column::initial(96.0).at_least(64.0).clip(true))
                .column(Column::initial(80.0).at_least(56.0).clip(true))
                .column(Column::initial(200.0).at_least(150.0).clip(true))
                .sense(egui::Sense::click_and_drag());

            if prev_width.is_some_and(|w| (w - avail_width).abs() > 1.0) {
                table.reset();
            }
            ctx.data_mut(|d| d.insert_temp(width_key, avail_width));

            table
                .header(header_height, |mut header| {
                    header.col(|ui| {
                        if sort_header(
                            ui,
                            &pal,
                            tr(lang, Msg::ColName),
                            self.sort_col == SortColumn::Name,
                            self.sort_asc,
                            false,
                            None,
                        )
                        .clicked()
                        {
                            sort_toggle = Some(SortColumn::Name);
                        }
                    });
                    header.col(|ui| {
                        if sort_header(
                            ui,
                            &pal,
                            tr(lang, Msg::ColSize),
                            self.sort_col == SortColumn::Size,
                            self.sort_asc,
                            true,
                            None,
                        )
                        .clicked()
                        {
                            sort_toggle = Some(SortColumn::Size);
                        }
                    });
                    header.col(|ui| {
                        if sort_header(
                            ui,
                            &pal,
                            tr(lang, Msg::ColCompressed),
                            self.sort_col == SortColumn::Packed,
                            self.sort_asc,
                            true,
                            None,
                        )
                        .clicked()
                        {
                            sort_toggle = Some(SortColumn::Packed);
                        }
                    });
                    header.col(|ui| {
                        if sort_header(
                            ui,
                            &pal,
                            tr(lang, Msg::ColRatio),
                            self.sort_col == SortColumn::Ratio,
                            self.sort_asc,
                            true,
                            None,
                        )
                        .clicked()
                        {
                            sort_toggle = Some(SortColumn::Ratio);
                        }
                    });
                    header.col(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add_space(10.0);
                        if sort_header(
                            ui,
                            &pal,
                            tr(lang, Msg::ColType),
                            self.sort_col == SortColumn::Method,
                            self.sort_asc,
                            false,
                            Some(78.0),
                        )
                        .clicked()
                        {
                            sort_toggle = Some(SortColumn::Method);
                        }
                        let type_opts = [
                            (EntryTypeFilter::All, tr(lang, Msg::FilterAll)),
                            (EntryTypeFilter::FilesOnly, tr(lang, Msg::FilterFiles)),
                            (EntryTypeFilter::FoldersOnly, tr(lang, Msg::FilterFolders)),
                        ];
                        if let Some(kind) = theme::check_dropdown(
                            ui,
                            &pal,
                            "th_type_filter",
                            92.0,
                            self.filter_type,
                            &type_opts,
                        ) {
                            self.filter_type = kind;
                        }
                    });
                })
                .body(|mut body| {
                    let body_rect = body.ui_mut().clip_rect();
                    spacing_y = body.ui_mut().spacing().item_spacing.y;
                    body_rect_captured = Some(body_rect);
                    let bg_resp = body.ui_mut().interact(
                        body_rect,
                        egui::Id::new("hz_entry_table_drag_bg"),
                        egui::Sense::click_and_drag(),
                    );
                    bg_clicked = bg_resp.clicked();
                    bg_drag_started = bg_resp.drag_started();
                    // 拖选时指针停留在视口上下边缘附近 → 自动滚动列表，
                    // 让一次拖动就能选中远超一屏的条目。
                    if self.drag_select.active {
                        let dt = ctx.input(|i| i.stable_dt);
                        if let Some(delta) =
                            drag_autoscroll_delta(body_rect, self.drag_select.current, dt)
                        {
                            // 逐帧步进（按 dt 计算速度），不再叠加平滑动画，避免追赶延迟。
                            body.ui_mut().scroll_with_delta_animation(
                                egui::vec2(0.0, delta),
                                egui::style::ScrollAnimation::none(),
                            );
                            ctx.request_repaint();
                        }
                    }
                    // O(1) virtual row rendering — smoothly handles 1,000,000+ entries!
                    body.rows(row_height, total_rows, |mut row| {
                        let vis_idx = row.index();
                        let entry_idx = self.filtered_indices[vis_idx];
                        let entry = &self.entries[entry_idx];
                        let is_selected = self.selected_indices.contains(&entry_idx);
                        row.set_selected(is_selected);

                        let (risk_level, risk_summary) = risk_map
                            .get(&entry.path)
                            .cloned()
                            .unwrap_or((hyperzip_core::RiskLevel::Safe, String::new()));
                        let muted = pal.text_muted;
                        let subtle = pal.text_subtle;

                        row.col(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add_space(10.0);
                            let (icon_rect, _) = ui
                                .allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                            let icon_color = if entry.is_dir {
                                pal.folder
                            } else if risk_level == hyperzip_core::RiskLevel::Critical {
                                pal.danger
                            } else if risk_level == hyperzip_core::RiskLevel::Warning {
                                pal.warn
                            } else if entry.encrypted {
                                pal.accent
                            } else {
                                muted
                            };
                            if entry.is_dir {
                                theme::paint_folder_glyph(ui.painter(), icon_rect, icon_color);
                            } else {
                                let filled =
                                    entry.encrypted || risk_level != hyperzip_core::RiskLevel::Safe;
                                theme::paint_file_glyph(
                                    ui.painter(),
                                    icon_rect,
                                    icon_color,
                                    filled,
                                );
                            }
                            let name_color = match risk_level {
                                hyperzip_core::RiskLevel::Critical => pal.danger,
                                hyperzip_core::RiskLevel::Warning => pal.warn,
                                hyperzip_core::RiskLevel::Safe => pal.text,
                            };
                            let display = {
                                let s = short_name(&entry.path);
                                if s.is_empty() {
                                    entry.path.as_str()
                                } else {
                                    s
                                }
                            };
                            let mut rich = RichText::new(display).size(13.5).color(name_color);
                            if risk_level == hyperzip_core::RiskLevel::Critical {
                                rich = rich.strong();
                            }
                            let label_resp = ui.add(egui::Label::new(rich).truncate());
                            let hover = if risk_level != hyperzip_core::RiskLevel::Safe {
                                tr(lang, Msg::TableRiskWarning)
                                    .replace("{path}", &entry.path)
                                    .replace("{summary}", &risk_summary)
                            } else {
                                entry.path.clone()
                            };
                            let label_resp = label_resp.on_hover_text(hover);
                            let _ = label_resp;
                        });
                        row.col(|ui| {
                            if entry.is_dir {
                                right_cell(ui, "-", subtle);
                            } else {
                                right_cell(ui, &fmt_bytes(entry.size), muted);
                            }
                        });
                        row.col(|ui| {
                            if entry.is_dir || entry.compressed_size == 0 {
                                right_cell(ui, "-", subtle);
                            } else {
                                right_cell(ui, &fmt_bytes(entry.compressed_size), muted);
                            }
                        });
                        row.col(|ui| {
                            let resp = match ratio_percent(entry) {
                                Some(v) => right_cell(ui, &format!("{v:.1}%"), muted),
                                None => right_cell(ui, "-", subtle),
                            };
                            match ratio_percent(entry) {
                                Some(v) if v < 0.0 => {
                                    resp.on_hover_text(tr(lang, Msg::RatioTipNegative));
                                }
                                Some(_) => {
                                    resp.on_hover_text(tr(lang, Msg::RatioTip));
                                }
                                None => {}
                            }
                        });
                        row.col(|ui| {
                            ui.add_space(10.0);
                            let ty = if entry.is_dir {
                                tr(lang, Msg::TypeFolder).to_string()
                            } else {
                                let m = entry.method.trim();
                                if m.is_empty() {
                                    tr(lang, Msg::TypeFile).to_string()
                                } else {
                                    m.to_string()
                                }
                            };
                            ui.add(
                                egui::Label::new(RichText::new(ty).size(12.0).color(muted))
                                    .truncate(),
                            );
                        });

                        let resp = row.response();
                        if first_row_geom.is_none() {
                            first_row_geom = Some((vis_idx, resp.rect.top()));
                        }
                        if resp.secondary_clicked() && !is_selected {
                            self.selected_indices.clear();
                            self.selected_indices.insert(entry_idx);
                            self.last_selected_row = Some(entry_idx);
                        }
                        let single_file_selected = self.selected_indices.len() == 1
                            && self
                                .selected_indices
                                .iter()
                                .all(|&i| self.entries.get(i).is_some_and(|e| !e.is_dir));
                        let has_selection = !self.selected_indices.is_empty();
                        let can_edit = has_selection && !self.busy;
                        let writable = self
                            .archive_info
                            .as_ref()
                            .is_some_and(|info| info.format.is_writable());
                        let has_archive = self.current_path.is_some();
                        resp.context_menu(|ui| {
                            ui.set_min_width(210.0);
                            if ui
                                .add_enabled(
                                    single_file_selected,
                                    egui::Button::new(tr(lang, Msg::BtnPreview)),
                                )
                                .clicked()
                            {
                                preview_req = Some(entry_idx);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    can_edit,
                                    egui::Button::new(tr(lang, Msg::BtnExtractTo)),
                                )
                                .clicked()
                            {
                                ctx_extract_req = true;
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    can_edit && writable,
                                    egui::Button::new(tr(lang, Msg::BtnDeleteEntries)),
                                )
                                .clicked()
                            {
                                ctx_delete_req = true;
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    can_edit && writable && self.selected_indices.len() == 1,
                                    egui::Button::new(tr(lang, Msg::CtxRenameEntry)),
                                )
                                .clicked()
                            {
                                ctx_rename_req = true;
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    can_edit && writable,
                                    egui::Button::new(tr(lang, Msg::CtxMoveEntries)),
                                )
                                .clicked()
                            {
                                ctx_move_req = true;
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    can_edit,
                                    egui::Button::new(tr(lang, Msg::BtnCopyToClipboard)),
                                )
                                .clicked()
                            {
                                ctx_copy_req = true;
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    has_archive,
                                    egui::Button::new(tr(lang, Msg::BtnOpenContaining)),
                                )
                                .clicked()
                            {
                                ctx_reveal_req = true;
                                ui.close_menu();
                            }
                        });
                        if resp.drag_started() {
                            let (shift, ctrl) =
                                ctx.input(|i| (i.modifiers.shift, i.modifiers.ctrl));
                            let drag_out_candidate = !shift
                                && !ctrl
                                && (is_selected
                                    || (self.selected_indices.is_empty()
                                        && self.last_selected_row == Some(entry_idx)));
                            if drag_out_candidate {
                                if self.selected_indices.is_empty() {
                                    self.selected_indices.insert(entry_idx);
                                    self.last_selected_row = Some(entry_idx);
                                }
                                drag_out_req = true;
                            } else if !self.drag_select.active {
                                drag_select_start = Some(shift);
                            }
                        }
                        if resp.clicked() && !self.drag_select.active {
                            let (ctrl, shift) =
                                ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
                            if shift {
                                if let Some(anchor) = self.last_selected_row {
                                    if let Some(ai) =
                                        self.filtered_indices.iter().position(|&x| x == anchor)
                                    {
                                        let (lo, hi) = if ai <= vis_idx {
                                            (ai, vis_idx)
                                        } else {
                                            (vis_idx, ai)
                                        };
                                        for &idx in &self.filtered_indices[lo..=hi] {
                                            if !self.selected_indices.remove(&idx) {
                                                self.selected_indices.insert(idx);
                                            }
                                        }
                                    }
                                } else {
                                    self.selected_indices.clear();
                                    self.selected_indices.insert(entry_idx);
                                    self.last_selected_row = Some(entry_idx);
                                }
                            } else if ctrl {
                                if is_selected {
                                    self.selected_indices.remove(&entry_idx);
                                } else {
                                    self.selected_indices.insert(entry_idx);
                                }
                                self.last_selected_row = Some(entry_idx);
                            } else {
                                self.selected_indices.clear();
                                self.selected_indices.insert(entry_idx);
                                self.last_selected_row = Some(entry_idx);
                            }
                        }
                        if resp.double_clicked() {
                            if entry.is_dir {
                                dir_nav_req = Some(entry.path.clone());
                            } else if risk_level != hyperzip_core::RiskLevel::Safe
                                && !skip_risk_confirm
                            {
                                risk_confirm_req = Some((
                                    entry_idx,
                                    hyperzip_core::inspect_entry_risk(&entry.path),
                                ));
                            } else {
                                preview_req = Some(entry_idx);
                            }
                        }
                    });
                });
        }

        if let Some(body_rect) = body_rect_captured {
            self.drag_select.body_rect = Some(body_rect);
            self.drag_select.total_rows = total_rows;
            self.drag_select.row_height = row_height;
            self.drag_select.row_step = row_height + spacing_y;
            if let Some((vis_idx, top)) = first_row_geom {
                self.drag_select.row0_vis = vis_idx;
                self.drag_select.row0_top = top;
            }
            if self.drag_select.active {
                // 用本帧的最新行几何换算锚点的屏幕位置（滚轮/自动滚动后
                // 锚点贴在原条目上），再按内容坐标重算选区。
                if self.drag_select.row_step > 0.5 && self.drag_select.total_rows > 0 {
                    let ds = &mut self.drag_select;
                    ds.start.y = ds.row0_top + (ds.anchor_row - ds.row0_vis as f32) * ds.row_step;
                }
                self.apply_drag_box();
            }
        }
        if bg_clicked && !self.drag_select.active {
            self.selected_indices.clear();
            self.last_selected_row = None;
            ctx.request_repaint();
        }
        if let Some(flip) = drag_select_start {
            if !self.drag_select.active {
                self.begin_drag_select(ctx, flip);
            }
        } else if bg_drag_started && !self.drag_select.active {
            let flip = ctx.input(|i| i.modifiers.shift);
            self.begin_drag_select(ctx, flip);
        }
        if self.drag_select.active {
            // 选区锚点可能已被滚动带到视口之外，绘制时裁剪到表格视口内。
            let mut a = self.drag_select.start;
            let mut b = self.drag_select.current;
            if let Some(body_rect) = self.drag_select.body_rect {
                for p in [&mut a, &mut b] {
                    p.x = p.x.clamp(body_rect.left(), body_rect.right());
                    p.y = p.y.clamp(body_rect.top(), body_rect.bottom());
                }
            }
            let rect = egui::Rect::from_two_pos(a, b);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("hz_drag_select_overlay"),
            ));
            painter.rect_filled(rect, 2.0, theme::with_alpha(pal.accent, 0.18));
            painter.rect_stroke(
                rect,
                2.0,
                egui::Stroke::new(1.0_f32, pal.accent),
                egui::StrokeKind::Inside,
            );
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        if self.filter_type != prev_type {
            type_filter_changed = true;
        }
        if let Some(col) = sort_toggle {
            if self.sort_col == col {
                self.sort_asc = !self.sort_asc;
            } else {
                self.sort_col = col;
                self.sort_asc = true;
            }
            self.resort_current_view();
            // Re-sorting happens after this frame's rows were painted: repaint
            // right away so the new order and arrow show without waiting for input.
            ctx.request_repaint();
        }
        if type_filter_changed {
            self.rebuild_filter_and_sort();
        }
        if let Some(dir) = dir_nav_req {
            self.navigate_to_dir(&dir);
        }
        if drag_out_req && !self.drag_out_guard {
            self.trigger_virtual_drag_out();
        }
        if let Some(req) = risk_confirm_req {
            self.pending_risk_entry = Some(req);
        }
        if let Some(idx) = preview_req {
            self.preview_entry(ctx, idx);
        }
        if ctx_copy_req && !self.busy {
            self.copy_selected_to_clipboard();
        }
        if ctx_delete_req && !self.busy {
            self.delete_selected_entries();
        }
        if ctx_rename_req && !self.busy {
            self.open_rename_selected_prompt();
        }
        if ctx_move_req && !self.busy {
            self.open_move_selected_prompt();
        }
        if ctx_extract_req && !self.busy {
            self.extract_selected_interactive();
        }
        if ctx_reveal_req {
            if let Some(path) = self.current_path.clone() {
                open_in_explorer(&path, true);
                self.status_message =
                    tr(lang, Msg::LocatedInExplorer).replace("{path}", &path.display().to_string());
                self.status_is_error = false;
            }
        }
    }
}
