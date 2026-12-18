//! GPUI front end for the headless editor in `fe-editor`.
//!
//! [`EditorView`] owns an [`fe_editor::EditorModel`] and turns input into
//! commands, run through `fe-command`'s registries ([`commands`]); keys are
//! matched by `fe-keymap` ([`keymap`]), which also gives the menu bar
//! ([`menu`]) its shortcuts;
//! [`element::EditorElement`] lays out the visible rows with
//! [`fe_display::layout`], shaping them with GPUI and colouring them by
//! `fe-syntax`, then paints the result, with the buffer's diagnostics as
//! squiggles and gutter marks, and their messages in a popover on hover
//! (`hover`), with what the host's [`HoverProvider`] says about the word
//! there, or at the caret on `editor.show_hover`, and a completion menu
//! (`completion_menu`) of what the host's [`CompletionProvider`] offers at
//! the caret, and signature help (`signature_help`) from the host's
//! [`SignatureHelpProvider`] above the caret while a call's arguments are
//! typed. Vim mode, one app-wide switch
//! ([`set_vim_enabled`]), routes an editor's keys through `fe-vim`. An
//! editor is a kiln-shell pane item ([`pane_item`]).

pub mod color_swatches;
pub mod commands;
pub mod completion_menu;
pub mod diff_view;
mod element;
mod file_viewer;
mod gutter_annotations;
mod hex_viewer;
mod hover;
mod image_viewer;
pub mod inlay_hints;
mod inline_diagnostics;
pub mod keymap;
mod keymap_remap_conflicts;
pub mod l10n;
pub mod lens;
mod link_ranges;
mod memory;
pub mod menu;
pub mod pane_item;
mod pdf_notice;
mod server_folds;
pub mod signature_help;
mod theme;
mod timing;
mod view;
mod vim;
pub mod virtual_padding;

pub use color_swatches::ColorSwatch;
pub use completion_menu::{CompletionFuture, CompletionProvider, ResolveFuture};
pub use diff_view::{DiffSide, DiffView};
pub use element::{
    BreakpointGlyph, ChevronKind, DrawnAnnotations, DrawnBreakpoint, DrawnChevron, DrawnGutter,
    DrawnLaneGlyph, DrawnPeerCursors, DrawnPeerFlag, DrawnPill, DrawnProposalHeader,
    DrawnStickyRow, DrawnText,
};
pub use element::{Faces, SpanStyle, text_runs};
pub use fe_config::{
    EditorSettings, SettingsEvent, StickyScrollSettings,
    settings::{InlineDiagnostics, RenderWhitespace},
    theme::EditorPalette,
};
use fe_editor::diagnostics::Severity;
pub use fe_keymap;
use fe_syntax::Highlight;
pub use file_viewer::{FileViewer, FileViewerEvent};
use gpui::{App, Hsla, Pixels, SharedString, px};
pub use gutter_annotations::{GutterAnnotation, GutterAnnotations};
pub use hex_viewer::{
    HexColumn, HexViewer, HexViewerEvent, InputCommand as HexInputCommand,
    KEY_CONTEXT as HEX_VIEWER_CONTEXT,
};
pub use hover::{
    CALLER_COUNT_CAP, CallerCountFuture, DefinitionFuture, HoverCardPart, HoverCardText,
    HoverContent, HoverDefinition, HoverFuture, HoverProvider, MarkdownRenderer, PaintedHoverCard,
};
pub use image_viewer::pane_item::status as image_status;
pub use image_viewer::{
    ImageViewer, KEY_CONTEXT as IMAGE_VIEWER_CONTEXT, Zoom as ImageZoom, size_text,
};
pub use inlay_hints::{InlayHint, InlayHintFuture, InlayHintHost, InlayHintKind};
pub use lens::{Lens, LensItem, LensProvider};
pub use memory::EditorMemory;
pub use pdf_notice::{
    KEY_CONTEXT as PDF_NOTICE_CONTEXT, OPEN_IN_DEFAULT_APP as PDF_OPEN_IN_DEFAULT_APP, PdfNotice,
};

pub use fe_display::minimap::MinimapOptions;
pub use fe_vim::search::set_time_limit as set_vim_time_limit;
pub use keymap::{default_keymap, keymap_report, set_user_keymap};
pub use keymap_remap_conflicts::{RemapConflict, remap_keymap_conflicts};
pub use pane_item::{SaveFixes, SaveHook, set_restore_style};
pub use signature_help::{
    Parameter, Signature, SignatureContext, SignatureHelp, SignatureHelpFuture,
    SignatureHelpProvider, SignatureTrigger,
};
pub use theme::{ActivePalette, editor_palette, set_editor_palette};

/// The colour a decoration `tint` resolves to in `theme`, before its kind's fade.
pub fn decoration_tint_color(theme: &EditorTheme, tint: fe_editor::decorations::Tint) -> Hsla {
    element::decoration_tint_color(theme, tint)
}
pub use timing::{FrameTiming, FrameTimings};
pub use view::EditorView;
pub use view::GhostTextEvent;
pub use view::PasteMode;
pub use view::line_numbers;
pub use view::minimap_options;
pub use view::{
    BreakpointHandlers, BreakpointMark, BreakpointMenuItem, BreakpointState, FrameArrow, GlyphKind,
    GutterGlyph, LaneGlyph, LaneGlyphClick, LaneGlyphKind,
};
pub use view::{
    EditorMenuItem, EditorMenuProvider, EditorMenuRequest, EditorMenuTicket,
    set_editor_menu_provider,
};
pub use view::{FLAG_SHOWS, PeerCursor};
pub use view::{HostBlock, HostBlockKind, ReservedBlock};
pub use view::{ProposalBadge, ProposalEvent};
pub use vim::{
    apply_vim_reload, set_host_catalog, set_host_commands, set_vim_clipboard, set_vim_enabled,
    set_vim_highlight_yank, set_vim_inccommand, set_vim_incsearch, set_vim_jump_on_s,
    set_vim_jump_style, set_vim_quick_scope, set_vim_remaps, set_vim_replace_with_register,
    set_vim_search_case, set_vim_subword_motions, set_vim_which_key, set_vim_which_key_groups,
    vim_enabled, vim_registers,
};

/// The which-key popup's reader of command titles, for a host's tests:
/// [`which_key::command_title`] is the title the popup shows for a command,
/// through its registry's `label()` in the active locale.
pub mod which_key {
    pub use crate::vim::which_key::command_title;
}

/// The id of the `Read-only` status item of the file and hex viewers: on
/// the right, before the cursor.
pub(crate) const READ_ONLY_STATUS: &str = "read_only";

/// Key context active while an editor is focused: the `fe-command`
/// context name, so keymap and command predicates agree.
pub const KEY_CONTEXT: &str = fe_editor::commands::CONTEXT;

/// [`init_with_keymap`] with the built-in keymap alone.
pub fn init(cx: &mut App) {
    init_with_keymap(cx, default_keymap());
}

/// Registers the app's commands (`app.quit`) and routes every keystroke
/// through `keymap`, dispatching what it binds as a
/// [`commands::RunCommand`]. `keymap` is the built-in
/// [`fe_keymap::DEFAULT_MACOS`] with the user's layer, if any, over it, as
/// [`fe_keymap::KeymapStore`] loads it. Swap it with [`set_user_keymap`].
pub fn init_with_keymap(cx: &mut App, keymap: impl Into<std::sync::Arc<fe_keymap::Keymap>>) {
    commands::init(cx);
    keymap::init(keymap.into(), cx);
}

/// The keymap keys are matched against, the defaults with the user's layer
/// over them: for menus' shortcuts ([`menu`]) and tooltips. Empty before
/// [`init`].
pub fn current_keymap(cx: &App) -> std::sync::Arc<fe_keymap::Keymap> {
    keymap::current(cx)
}

/// Colours and metrics for the editor. The metrics come from
/// [`EditorSettings`], the colours from an [`EditorPalette`]
/// ([`EditorTheme::from_palette`], [`EditorView::set_colors`]).
#[derive(Clone, Debug, PartialEq)]
pub struct EditorTheme {
    pub font_family: SharedString,
    /// Whether the font's ligatures are shaped (`calt` on) or not.
    pub font_features: gpui::FontFeatures,
    /// What spans a theme styles `cursive` are drawn in: the italic of
    /// `editor.cursive_font_family` with `editor.cursive_font_features` on
    /// (and `calt` as `font_features` has it), scaled to the editor font's
    /// advance. `None` when that family is unset or not installed: they're
    /// drawn italic.
    pub cursive_font: Option<gpui::Font>,
    pub font_size: Pixels,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    pub background: Hsla,
    pub foreground: Hsla,
    pub gutter_foreground: Hsla,
    pub gutter_active_foreground: Hsla,
    pub active_line: Hsla,
    pub selection: Hsla,
    pub cursor: Hsla,
    /// Each diagnostic severity's squiggle and gutter mark.
    pub error: Hsla,
    pub warning: Hsla,
    pub information: Hsla,
    pub hint: Hsla,
    /// The hover popover's.
    pub popover_background: Hsla,
    pub popover_border: Hsla,
    /// A vim jump's live label's box.
    pub jump_label: Hsla,
    /// A vim jump's preview and concealed labels' box.
    pub jump_label_preview: Hsla,
    /// The glyph on a jump label's box.
    pub jump_label_foreground: Hsla,
    /// The flash over text a vim yank took.
    pub vim_yank_highlight: Hsla,
    /// The underline under a char `f{c}` or `F{c}` reaches.
    pub quick_scope_primary: Hsla,
    /// The underline under a word's char only a count's `f` or `F` reaches.
    pub quick_scope_secondary: Hsla,
    /// The git change bar of added rows.
    pub change_added: Hsla,
    /// The git change bar of modified rows.
    pub change_modified: Hsla,
    /// The git change mark where rows were deleted.
    pub change_deleted: Hsla,
    /// A diff view's added and removed rows: the right and left side of a
    /// modified pair too.
    pub diff_added_row: Hsla,
    pub diff_removed_row: Hsla,
    /// A diff view's changed words, over their row's colour.
    pub diff_added_word: Hsla,
    pub diff_removed_word: Hsla,
    /// The hatch on a diff view's filler rows.
    pub diff_filler: Hsla,
    /// A vertical line at an indent level.
    pub indent_guide: Hsla,
    /// The indent guide of the block the caret is in.
    pub indent_guide_active: Hsla,
    /// Behind sticky scroll's band of pinned scope headers.
    pub sticky_scroll_background: Hsla,
    /// The line under the band, painted when it isn't transparent.
    pub sticky_scroll_border: Hsla,
    /// The shadow fading down from the band.
    pub sticky_scroll_shadow: Hsla,
    /// Behind a band row under the pointer.
    pub sticky_scroll_hover: Hsla,
    /// The marks on spaces and tabs `render_whitespace` draws.
    pub whitespace: Hsla,
    /// The lines `rulers` draws.
    pub ruler: Hsla,
    /// Sticky scroll's settings, `editor.sticky_scroll`: whether its band is
    /// drawn, how many rows it pins, where its scopes come from and whether
    /// its text scrolls sideways.
    pub sticky_scroll: StickyScrollSettings,
    /// The vim mode's status bar segment in normal mode, operator pending
    /// and while a jump is pending.
    pub vim_mode_normal: Hsla,
    /// The vim mode's segment in insert mode.
    pub vim_mode_insert: Hsla,
    /// The vim mode's segment in the three visual modes.
    pub vim_mode_visual: Hsla,
    /// The vim mode's segment in replace mode.
    pub vim_mode_replace: Hsla,
    /// The segment on vim's command line.
    pub vim_mode_command: Hsla,
    /// The label on every vim mode's segment.
    pub vim_mode_foreground: Hsla,
    /// Whether indent guides are drawn, from `editor.indent_guides`.
    pub indent_guides: bool,
    /// The brackets of pairs by nesting depth, outermost first, round again
    /// past the third.
    pub brackets: [Hsla; 3],
    /// Whether bracket pairs take `brackets`, from
    /// `editor.bracket_pair_colors`.
    pub bracket_pair_colors: bool,
    /// Which spaces and tabs show a mark, from `editor.render_whitespace`.
    pub render_whitespace: RenderWhitespace,
    /// The columns a ruler is drawn at, from `editor.rulers`.
    pub rulers: Vec<i32>,
    /// Which diagnostics show their message after their row, from
    /// `editor.inline_diagnostics`.
    pub inline_diagnostics: InlineDiagnostics,
    /// Behind a find or search match.
    pub find_match: Hsla,
    /// Behind the other matches when one is the current match.
    pub find_match_other: Hsla,
    /// Behind the symbol under the caret and its other uses.
    pub identifier_highlight: Hsla,
    /// The gutter's lane beside rows an agent wrote: the agent's colour,
    /// [`Tint::Agent`](fe_editor::decorations::Tint::Agent)'s.
    pub agent_lane: Hsla,
    /// Behind the rows an agent's pending hunk replaces: the agent's soft
    /// ground, [`Tint::Agent`](fe_editor::decorations::Tint::Agent)'s band.
    pub agent_row: Hsla,
    /// The gutter's test-coverage marks
    /// ([`GutterMark::Coverage`](fe_editor::decorations::GutterMark::Coverage)):
    /// rows a test run covered, rows none ran, and rows only some of whose
    /// branches ran.
    pub coverage_covered: Hsla,
    pub coverage_uncovered: Hsla,
    pub coverage_partial: Hsla,
    /// Behind the fold chevron under the pointer.
    pub fold_hover: Hsla,
    /// Behind the minimap.
    pub minimap_background: Hsla,
    /// The minimap's slider over the visible rows: at rest, under the
    /// pointer and while it's dragged.
    pub minimap_slider: Hsla,
    pub minimap_slider_hover: Hsla,
    pub minimap_slider_active: Hsla,
    /// The minimap's marks for the selection, find matches, and error and
    /// warning diagnostics.
    pub minimap_selection: Hsla,
    pub minimap_find_match: Hsla,
    pub minimap_error: Hsla,
    pub minimap_warning: Hsla,
    /// The minimap's git change marks.
    pub minimap_gutter_added: Hsla,
    pub minimap_gutter_modified: Hsla,
    pub minimap_gutter_deleted: Hsla,
    /// Text colour for each [`Highlight`], by [`Highlight::index`]; `None`
    /// uses `foreground`. Build it with [`fe_syntax::resolve_theme`].
    pub syntax: Vec<Option<Hsla>>,
    /// Font style for each [`Highlight`], resolved like `syntax`; `None`
    /// is the plain face. Nothing draws it yet.
    pub syntax_styles: Vec<Option<fe_config::FontStyle>>,
    /// A stopped debug session's current line: its opaque band,
    /// [`Tint::DebugCurrent`](fe_editor::decorations::Tint::DebugCurrent)'s.
    pub debug_current_line: Hsla,
    /// A selected caller frame's band,
    /// [`Tint::DebugFrame`](fe_editor::decorations::Tint::DebugFrame)'s.
    pub debug_frame_line: Hsla,
    /// An enabled breakpoint's glyph over the line numbers, verified or not.
    pub debug_breakpoint: Hsla,
    /// A disabled breakpoint's glyph.
    pub debug_breakpoint_disabled: Hsla,
    /// The frame arrows and the current line's band's edge: the accent.
    pub debug_frame_arrow: Hsla,
    /// Behind code in another language than the text around it: its
    /// faint ground,
    /// [`Tint::Embedded`](fe_editor::decorations::Tint::Embedded)'s.
    pub embedded_background: Hsla,
}

impl EditorTheme {
    /// Yohen, the default dark palette, with the default settings: the
    /// first installed font of a preferred list.
    pub fn default_dark(cx: &App) -> Self {
        Self::from_settings(&EditorSettings::default(), cx)
    }

    /// Yohen, the default dark palette, with the font and metrics of
    /// `settings`.
    pub fn from_settings(settings: &EditorSettings, cx: &App) -> Self {
        Self::from_palette(EditorPalette::fastedit_dark(), settings, cx)
    }

    /// Takes the font family, size and line height from `settings`, and
    /// whether indent guides, whitespace and rulers are drawn and bracket
    /// pairs coloured.
    pub fn set_metrics(&mut self, settings: &EditorSettings, cx: &App) {
        self.font_family = font_family(settings, cx);
        self.font_features = if settings.font_ligatures {
            gpui::FontFeatures::default()
        } else {
            gpui::FontFeatures::disable_ligatures()
        };
        self.cursive_font = cursive_font(settings, cx);
        self.font_size = px(settings.font_size as f32);
        self.line_height = settings.line_height as f32;
        self.indent_guides = settings.indent_guides;
        self.bracket_pair_colors = settings.bracket_pair_colors;
        self.sticky_scroll = settings.sticky_scroll.clone();
        self.render_whitespace = settings.render_whitespace;
        self.rulers = settings.rulers.clone();
        self.inline_diagnostics = settings.inline_diagnostics;
    }

    /// The editor's font: `font_family` with `font_features`.
    pub fn font(&self) -> gpui::Font {
        let mut font = gpui::font(self.font_family.clone());
        font.features = self.font_features.clone();
        font
    }

    /// The colour of a bracket pair `depth` pairs deep.
    pub fn bracket_color(&self, depth: usize) -> Hsla {
        self.brackets[depth % self.brackets.len()]
    }

    pub fn syntax_color(&self, highlight: Highlight) -> Option<Hsla> {
        self.syntax.get(highlight.index()).copied().flatten()
    }

    /// The colour diagnostics of `severity` are marked in.
    pub fn diagnostic_color(&self, severity: Severity) -> Hsla {
        match severity {
            Severity::Error => self.error,
            Severity::Warning => self.warning,
            Severity::Information => self.information,
            Severity::Hint => self.hint,
        }
    }
}

/// The font family `settings` names, or else the host's code family
/// ([`fe_ui::FontFamilies`]) if it's installed, or else the first installed
/// of a preferred list, which starts with Spline Sans Mono.
fn font_family(settings: &EditorSettings, cx: &App) -> SharedString {
    if let Some(family) = &settings.font_family {
        return family.clone().into();
    }
    let code = cx
        .try_global::<fe_ui::FontFamilies>()
        .and_then(|families| families.code.clone());
    if let Some(code) = code
        && kiln_platform::fonts::first_installed(&[&code], cx).is_some()
    {
        return code;
    }
    kiln_platform::fonts::mono_family(cx)
}

/// The font `settings.cursive_font_family` names, if it's installed: its
/// italic, where these families keep their script glyphs, with each of
/// `cursive_font_features` on, and `calt` off unless `font_ligatures` is on,
/// as the editor font has it.
fn cursive_font(settings: &EditorSettings, cx: &App) -> Option<gpui::Font> {
    let family = settings.cursive_font_family.as_deref()?;
    let family = kiln_platform::fonts::first_installed(&[family], cx)?;
    let mut features: Vec<(String, u32)> = (settings.cursive_font_features.iter())
        .map(|tag| (tag.clone(), 1))
        .collect();
    if !settings.font_ligatures {
        features.retain(|(tag, _)| tag != "calt");
        features.push(("calt".into(), 0));
    }
    Some(gpui::Font {
        style: gpui::FontStyle::Italic,
        features: gpui::FontFeatures(std::sync::Arc::new(features)),
        ..gpui::font(SharedString::from(family.to_owned()))
    })
}

/// The family the editor's popovers (hover, completion, signature help)
/// set their prose in: the host's UI family ([`fe_ui::FontFamilies`]), or
/// the platform's UI font when it set none.
pub fn ui_font_family(cx: &App) -> SharedString {
    cx.try_global::<fe_ui::FontFamilies>().map_or_else(
        || fe_ui::FontFamilies::default().ui,
        |families| families.ui.clone(),
    )
}

#[cfg(test)]
mod command_tests;
// An app that shapes text as Tenmoku does, for the in-crate font tests.
#[cfg(test)]
#[path = "../tests/support/core_text.rs"]
mod core_text;
#[cfg(test)]
mod cursive_font_tests;
#[cfg(test)]
mod cursor_line_tests;
#[cfg(test)]
mod fold_gutter_tests;
#[cfg(test)]
mod font_ligatures_tests;
#[cfg(test)]
mod go_to_bracket_tests;
#[cfg(test)]
mod keymap_tests;
#[cfg(test)]
mod line_numbers_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod scroll_off_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod theme_tests;
#[cfg(test)]
#[path = "vim_key_fallback_tests.rs"]
mod vim_key_fallback_tests;
#[cfg(test)]
mod wrap_column_tests;
