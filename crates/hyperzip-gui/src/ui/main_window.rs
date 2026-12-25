mod content_search;
mod search_bar;
mod search_popups;
mod shortcuts;
mod status_bar;
mod toolbar;
mod workspace;

use super::*;

impl HyperZipApp {
    pub(crate) fn render_main_ui(&mut self, ctx: &Context) {
        let lang = self.config.language;
        let dark = self.is_dark();
        let pal = theme::palette(&self.config, dark, self.translucent_active);
        self.handle_main_window_shortcuts(ctx);
        self.render_main_toolbar(ctx, &pal, lang);
        self.render_content_search_panel(ctx, &pal, lang);
        self.render_status_bar(ctx, &pal, lang);
        // ======================== RISK PANEL ========================
        if self.risk_panel_open && self.risk_report.is_some() {
            self.render_risk_panel(ctx, &pal);
        }
        self.render_main_workspace(ctx, &pal, lang);
        // ======================== MODAL DIALOGS ========================
        self.render_dialogs(ctx);
        self.render_adv_search_modal(ctx, &pal, lang);
        self.render_repack_modal(ctx, &pal);
        self.render_batch_convert_modal(ctx, &pal);

        // ======================== QUEUE PANEL ========================
        self.render_queue_panel(ctx);
    }
}
