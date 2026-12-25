use super::*;

impl HyperZipApp {
    pub(super) fn handle_main_window_shortcuts(&mut self, ctx: &Context) {
        if self.show_preview {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.close_preview();
            } else if !ctx.wants_keyboard_input() {
                if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
                    self.preview_adjacent_entry(ctx, -1);
                } else if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
                    self.preview_adjacent_entry(ctx, 1);
                }
            }
        } else if !ctx.wants_keyboard_input()
            && self.dialog == ActiveDialog::None
            && self.pending_risk_entry.is_none()
            && self.pending_readonly_drop.is_none()
        {
            if ctx.input(|i| i.key_pressed(Key::Space) || i.key_pressed(Key::Enter)) {
                if let Some(row) = self.last_selected_row {
                    self.preview_entry(ctx, row);
                }
            }
            if ctx.input(|i| i.key_pressed(Key::Delete))
                && !self.selected_indices.is_empty()
                && !self.busy
            {
                self.delete_selected_entries();
            }
        }
    }
}
