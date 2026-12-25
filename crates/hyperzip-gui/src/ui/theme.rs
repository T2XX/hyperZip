//! HyperZip design tokens and widget helpers.
//!
//! Single source of truth for the palette, radii, typography and control metrics
//! used across the whole application.

mod button;
mod icons;
mod input;
mod material;
mod modal;
mod palette;
mod settings;
mod widgets;

pub use self::button::{btn, btn_width, opts_button, Btn};
pub use self::icons::{icon_label, paint_file_glyph, paint_folder_glyph, paint_icon, Icon};
pub use self::input::{check_dropdown, filter_dropdown, fluent_slider, text_input};
pub use self::material::{apply_theme, apply_window_material, effective_material, WindowMaterial};
pub use self::modal::{
    modal, modal_actions, modal_body_max_height, modal_header, modal_shell, modal_width,
    window_frame,
};
pub use self::palette::{
    accent, color_to_hex, palette, parse_hex_color, resolve_seed, row_height, search_bar_colors,
    with_alpha, Palette,
};
#[allow(unused_imports)]
pub use self::palette::{preset_by_id, ThemePreset, PRESETS};
pub use self::settings::{
    accent_swatch, settings_card, settings_divider, settings_row, settings_section_header,
    theme_mode_card, ModePreview,
};
pub use self::widgets::{
    menu_frame, menu_item, pill, pill_size, risk_badge, risk_badge_width, scope_segment, state_chip,
};
