//! Theme selection and native window backdrop synchronization.

use super::*;

impl HyperZipApp {
    pub(crate) fn is_dark(&self) -> bool {
        match self.config.theme {
            ThemeMode::System => is_system_dark_mode(),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        }
    }

    pub(crate) fn apply_theme(&mut self, ctx: &Context) {
        crate::ui::theme::apply_theme(ctx, &self.config, self.is_dark(), self.translucent_active);
    }

    pub(super) fn sync_window_material(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let dark = self.is_dark();
        let material = crate::ui::theme::effective_material(&self.config);
        if self.applied_material == Some((material, dark)) {
            return;
        }
        self.applied_material = Some((material, dark));
        let active = crate::ui::theme::apply_window_material(frame, material, dark);
        let translucent = active && material != crate::ui::theme::WindowMaterial::None;
        if self.translucent_active != translucent {
            self.translucent_active = translucent;
            self.apply_theme(ctx);
        }
    }
}
