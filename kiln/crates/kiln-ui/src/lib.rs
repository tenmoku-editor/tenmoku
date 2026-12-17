// SPDX-License-Identifier: Apache-2.0

//! Kiln's widgets: GPUI elements styled by the active [`Theme`], which a
//! host makes active with [`set_theme`] and widgets read with `cx.theme()`
//! ([`ActiveTheme`]) as they render. The constructors that still take a
//! flat [`UiTheme`] ignore it; it remains for apps that set their chrome's
//! colours with [`set_ui_theme`], which sets the theme too. Views that
//! own an app's state, such as a project tree or a tab pane, build their
//! rows and tabs from these. A view that draws its own rows moves through
//! them with [`nav_key`] (by [`NavKey`], [`page_rows`] to a screen) or, in a
//! menu that wraps around, [`step_wrapping`]. A popup menu's highlight,
//! keys, hover and dismissal are a [`PopupMenu`]'s, drawn as a
//! [`MenuPanel`]. A [`DataTable`] is a [`TableModel`]'s rows and columns
//! as a virtualised, keyboard- and screen-reader-ready grid. A [`Scrubber`] is a strip of marks with a handle
//! dragged between them. Anything that moves does it with a [`Tween`]. Text
//! goes to the system clipboard through [`clipboard::write_text`], which
//! records it in the app's clipboard history.
//!
//! Depends on GPUI and kiln-core (theme data, and [`TextField`]'s editing
//! model). Written for kiln, except [`TextField`], which is based on GPUI's
//! Apache-2.0 input example (see its header); none of gpui-kit is used in
//! it.

mod a11y;
mod activity_rail;
mod assets;
mod badge;
mod breadcrumbs;
pub mod clipboard;
mod controls;
mod data_table;
mod empty_state;
mod file_icons;
mod file_icons_coloured;
mod file_icons_tinted;
mod highlighted_label;
mod icon_button;
pub mod l10n;
mod layout;
mod list;
mod menu_bar;
mod motion;
mod nav;
mod palette;
mod popup_menu;
mod prompt;
mod roles;
mod scroll_area;
mod scrubber;
mod segmented;
mod spinner;
mod split_pane;
mod status_bar;
mod tab_bar;
mod tabs;
pub mod text_field;
mod text_input;
mod theme;
mod toggle_button;
mod tooltip;
mod tree;
mod tree_row;

#[cfg(any(test, feature = "test-support"))]
pub use a11y::{
    ActionNode, Node, actions, clear_nodes, nodes, perform, perform_in, set_listening_for_tests,
};
pub use a11y::{Announcer, Politeness, Role, States, announce, node, node_with, on_action};
pub use activity_rail::{ActivityRail, RAIL_WIDTH, RailButton};
pub use assets::Assets;
pub use badge::{BADGE_OVERHANG, BADGE_RING, Badge, BadgeTone};
pub use breadcrumbs::{Breadcrumbs, Crumb, CrumbKind, TOOLBAR_HEIGHT};
pub use controls::{Button, ButtonSize, ButtonVariant, Checkbox, Switch};
pub use controls::{ButtonLook, DISABLED_OPACITY, TOGGLE_ON_ALPHA, focus_ring};
pub use data_table::{
    CellStyle, DataTable, DataTableEvent, SortState, TableCell, TableLook, TableModel,
};
pub use empty_state::EmptyState;
pub use file_icons::{
    BuildFiles, FolderContext, Icon, IconRef, IconSet, LucideIcons, file_icon, file_icon_path,
    file_icon_ref, folder_icon, folder_icon_path, folder_icon_ref, folder_icon_ref_in,
    folder_icon_ref_named, icon_set, reset_icon_set, set_icon_set,
};
pub use file_icons_coloured::ColouredIcons;
pub use file_icons_tinted::TintedIcons;
pub use highlighted_label::{HighlightedLabel, char_ranges};
pub use icon_button::IconButton;
pub use layout::{h_flex, v_flex};
pub use list::{List, ListDelegate, ListEvent, ListRow, OwnedRows, RowState, RowsOwner};
pub use menu_bar::{MENU_BAR_HEIGHT, MenuEntry, MenuPanel, MenuStrip};
pub use motion::{
    KEPT_TWEEN_FRAMES, MOTION_BASE, MOTION_FAST, MOTION_MAX, Tween, TweenFrame, TweenFrames,
    TweenSample, ease_out_cubic, set_motion, take_tween_frames,
};
pub use nav::{NavKey, nav_key, page_rows, step_wrapping};
pub use palette::{PALETTE_WIDTH, PaletteFrame};
pub use popup_menu::{
    FocusReturn, MenuFocus, MenuInput, MenuModifiers, MenuOf, OnMenuInput, PopupMenu,
    menu_key_context,
};
pub use prompt::{PROMPT_WIDTH, Prompt, prompt_renderer};
pub use roles::{
    BOTTOM_PANEL_DEFAULT, CODE, CODE_SMALL, FOCUS_RING, FamilySlot, FloatSurface, FocusRing,
    FontFamilies, PAGE_TITLE, SECTION_HEADING, SHADOW_FLOAT, Shadow, TextRole, UI_BODY, UI_HEADING,
    UI_LABEL, UI_SMALL, float_shadow, glyph, height, radius, space, width,
};
pub use scroll_area::{SCROLLBAR_WIDTH, ScrollArea};
pub use scrubber::{SCRUBBER_HEIGHT, Scrubber, ScrubberMark, ScrubberStyle};
pub use segmented::SegmentedControl;
#[cfg(any(test, feature = "test-support"))]
pub use spinner::{DrawnSpinner, take_drawn_spinners};
pub use spinner::{SPINNER_TURN, Spinner, spin_angle};
pub use split_pane::{SplitPane, SplitPaneEvent};
pub use status_bar::{
    StatusBarFrame, StatusEntry, StatusEntryColors, StatusFill, StatusTone, status_entry_colors,
};
pub use tab_bar::{TAB_HEIGHT, Tab, TabBar};
pub use tabs::{Tabs, TabsEvent};
pub use text_field::{TextField, TextFieldEvent};
pub use text_input::{SettleEdit, Settled, TextInput, TextInputEvent, Typed};
pub use theme::{
    ActiveTheme, ActiveUiTheme, Appearance, Color, GlobalTheme, ROW_HEIGHT, Theme, ThemeData,
    ThemeMode, Tokens, UiTheme, follow_system_appearance, hsla, observe_system_appearance,
    set_theme, set_theme_mode, set_themes, set_ui_theme, system_appearance_changed, ui_theme,
};
pub use toggle_button::ToggleButton;
pub use tooltip::{Tooltip, tooltip_text, tooltip_with_live_shortcut, tooltip_with_shortcut};
pub use tree::{Tree, TreeEvent, TreeModel};
pub use tree_row::{CHEVRON_WIDTH, ICON_SIZE, TREE_INDENT, TreeRow};
// A tree row's badge column, and the dot a folder's mark is.
pub use tree_row::{BADGE_COLUMN, DOT_SIZE};

#[cfg(test)]
mod tests;

type ClickHandler = Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App)>;
