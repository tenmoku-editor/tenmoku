// SPDX-License-Identifier: Apache-2.0

mod a11y;
mod a11y_actions;
mod a11y_chrome;
mod a11y_lifecycle;
mod active_theme;
mod assets;
mod b3_controls;
mod b3_keyboard;
mod batch_grammar_icons;
mod button_command;
mod coloured_icon_set;
mod coloured_icons;
mod controls;
mod data_table;
mod data_table_editing;
mod empty_state;
mod file_icon_set;
mod file_icons;
mod float_surfaces;
mod icon_stroke;
mod layout;
mod list;
mod list_vim_keys;
mod menu_panel;
mod module_folder_icons;
mod nav_step;
mod popup_menu;
mod prompt;
mod roles;
mod scrubber;
mod tabs;
mod text_field;
mod text_input;
mod text_input_a11y;
mod text_input_ime;
mod theme_tokens;
mod tinted_grammar_icons;
mod tinted_icon_set;
mod tinted_language_icons;
mod tinted_project_icons;
mod tooltip_text;
mod tree;
mod tree_row;
mod tree_row_icon_color;
mod tree_row_status;
mod ui_theme_compat;

use gpui::VisualTestContext;

/// Draws a frame, once whatever's pending has run.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// Presses `keys`, then draws.
fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    draw(cx);
}

/// A floating surface's look as drawn: who drew it, its fill, its edge and
/// its shadows.
pub(crate) type FloatLook = (&'static str, gpui::Hsla, gpui::Hsla, Vec<gpui::BoxShadow>);

thread_local! {
    static FLOATS: std::cell::RefCell<Vec<FloatLook>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records one floating surface's look: `FloatSurface` calls it as it
/// styles an element.
pub(crate) fn record_float(
    who: &'static str,
    fill: gpui::Hsla,
    edge: gpui::Hsla,
    shadows: Vec<gpui::BoxShadow>,
) {
    FLOATS.with(|floats| floats.borrow_mut().push((who, fill, edge, shadows)));
}

/// The floating surfaces' looks recorded since the last call, oldest first.
fn take_floats() -> Vec<FloatLook> {
    FLOATS.with(|floats| std::mem::take(&mut *floats.borrow_mut()))
}
