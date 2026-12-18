//! The editor's colours in a theme. kiln owns theme files, the dark and
//! light pair, the mode and the user's theme file
//! (docs/decisions/app-framework.md §8); a Tenmoku theme file adds two app
//! tables to kiln's format ([`EXTENSIONS`]), which kiln keeps as
//! [`ThemeData::extensions`] for this module to read:
//!
//! ```toml
//! appearance = "light"
//!
//! [editor]
//! background = "#fafafa"
//!
//! [syntax]
//! keyword = "#d00000"
//! "function.method" = "#123456"
//! ```
//!
//! Whatever a theme leaves out takes the bundled palette's colour for its
//! appearance ([`EditorPalette::fastedit_dark`],
//! [`EditorPalette::fastedit_light`]). Turning colours into GPUI's lives in
//! the UI crates, so this stays GPUI-free.
//!
//! A theme may also have colour-blind colours, a `[color_blind]` table of
//! kiln tokens and `[editor]` keys that `workbench.color_blind_mode` lays
//! over it ([`color_blind`]):
//!
//! ```toml
//! [color_blind.status]
//! success = "#58b1f6"
//!
//! [color_blind.editor]
//! change_added = "#58b1f6"
//! ```

use std::{path::Path, sync::LazyLock};

use kiln_core::theme::{
    Appearance, Contrast, HIGH_CONTRAST_TEXT, TOKEN_KEYS, ThemeData, ThemeFile, at_least, over,
    resolve, room_for_text,
};
use toml::{Table, Value};

pub use kiln_core::theme::Color;

/// The app tables a Tenmoku theme file has, beside kiln's own keys: for
/// [`ThemeFile::load`] and [`ThemeFile::parse`], and kiln's user theme.
pub const EXTENSIONS: &[&str] = &["editor", "syntax", "syntax_style", "terminal", COLOR_BLIND];

/// The app table of a theme's colour-blind colours ([`color_blind`]).
pub const COLOR_BLIND: &str = "color_blind";

/// `theme` in colour-blind mode (`workbench.color_blind_mode`): its
/// `[color_blind]` table laid over it, then taken out, so a theme it's
/// been laid over is left as it is. The table's `editor` table replaces
/// those keys of the theme's `[editor]` table; its other tables are kiln
/// token groups (`status`, `vcs`…), whose tokens replace the theme's, and
/// the tokens derived from them follow ([`resolve`]): `vcs.added` follows
/// `status.success`. A theme without the table is returned as it is. A key
/// that isn't a token, or a value that isn't a colour, is left out with a
/// warning naming its dotted key; the `editor` table's are
/// [`EditorPalette::for_theme`]'s to warn about.
pub fn color_blind(theme: &ThemeData) -> (ThemeData, Vec<String>) {
    let mut theme = theme.clone();
    let Some(table) = theme.extensions.remove(COLOR_BLIND) else {
        return (theme, Vec::new());
    };
    let mut warnings = Vec::new();
    let mut tokens = Vec::new();
    for (group, value) in &table {
        let Value::Table(keys) = value else {
            warnings.push(unknown_key([COLOR_BLIND, group].join(".")));
            continue;
        };
        if group == "editor" {
            let editor = theme.extensions.entry(group.clone()).or_default();
            editor.extend(keys.iter().map(|(key, value)| (key.clone(), value.clone())));
            continue;
        }
        for (key, value) in keys {
            let token = [group.as_str(), key].join(".");
            let dotted = [COLOR_BLIND, &token].join(".");
            match TOKEN_KEYS.iter().find(|known| **known == token) {
                None => warnings.push(unknown_key(dotted)),
                Some(known) => match color(value) {
                    Ok(color) => tokens.push((*known, color)),
                    Err(message) => warnings.push(key_problem(&dotted, message)),
                },
            }
        }
    }
    theme.tokens = resolve(tokens, Some(&theme.tokens));
    (theme, warnings)
}

/// A table of named colours: the struct, and its keys for parsing.
macro_rules! colors {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct $name {
            $($(#[$field_meta])* pub $field: Color,)*
        }

        impl $name {
            /// Every key, in declaration order.
            pub const KEYS: &[&str] = &[$(stringify!($field)),*];

            /// The colour at `key`, if there's such a key.
            pub fn get(&self, key: &str) -> Option<Color> {
                match key {
                    $(stringify!($field) => Some(self.$field),)*
                    _ => None,
                }
            }

            fn get_mut(&mut self, key: &str) -> Option<&mut Color> {
                match key {
                    $(stringify!($field) => Some(&mut self.$field),)*
                    _ => None,
                }
            }
        }
    };
}

colors! {
    /// The text editor's colours, apart from syntax highlighting: a theme's
    /// `[editor]` table.
    EditorColors {
        background,
        foreground,
        gutter_foreground,
        /// The gutter's number on the caret's line.
        gutter_active_foreground,
        /// Behind the caret's line.
        active_line,
        selection,
        cursor,
        /// Error diagnostics.
        error,
        /// Warning diagnostics.
        warning,
        /// Information diagnostics.
        information,
        /// Hint diagnostics.
        hint,
        /// Behind hover and completion popovers.
        popover_background,
        popover_border,
        /// A vim jump's live label: the box of a label that picks its target.
        jump_label,
        /// A vim jump's preview label, the one `{c2}` would give its match,
        /// and a concealed label's box, one on another page.
        jump_label_preview,
        /// The glyph on a jump label's box.
        jump_label_foreground,
        /// The flash over text a vim yank took.
        vim_yank_highlight,
        /// The underline under a char `f{c}` or `F{c}` reaches (quick-scope's
        /// primary).
        quick_scope_primary,
        /// The underline under a word's char only `2f{c}` or `2F{c}` reaches
        /// (quick-scope's secondary).
        quick_scope_secondary,
        /// The gutter bar of rows added since the git base.
        change_added,
        /// The gutter bar of rows modified since the git base.
        change_modified,
        /// The mark where rows were deleted since the git base.
        change_deleted,
        /// Behind a diff view's added rows, and the right side's rows of a
        /// modified pair, VS Code's diffEditor.insertedLineBackground.
        diff_added_row,
        /// Behind a diff view's removed rows, and the left side's rows of a
        /// modified pair, VS Code's diffEditor.removedLineBackground.
        diff_removed_row,
        /// Behind the changed words of a diff view's added rows, over
        /// `diff_added_row`, VS Code's diffEditor.insertedTextBackground.
        diff_added_word,
        /// Behind the changed words of a diff view's removed rows, over
        /// `diff_removed_row`, VS Code's diffEditor.removedTextBackground.
        diff_removed_word,
        /// The diagonal hatch on a diff view's filler rows, across from the
        /// other side's added or removed rows, VS Code's
        /// diffEditor.diagonalFill.
        diff_filler,
        /// A vertical line at an indent level.
        indent_guide,
        /// The indent guide of the block the caret is in.
        indent_guide_active,
        /// Behind sticky scroll's band of pinned scope headers.
        sticky_scroll_background,
        /// The line under the band, when it's visible.
        sticky_scroll_border,
        /// The shadow fading down from the band.
        sticky_scroll_shadow,
        /// Behind a band row under the pointer.
        sticky_scroll_hover,
        /// The marks `editor.render_whitespace` draws on spaces and tabs, VS
        /// Code's editorWhitespace.foreground.
        whitespace,
        /// The lines `editor.rulers` draws, VS Code's editorRuler.foreground.
        ruler,
        /// The vim mode's segment in the status bar in normal mode, operator
        /// pending or while a jump is pending.
        vim_mode_normal,
        /// The vim mode's segment in insert mode.
        vim_mode_insert,
        /// The vim mode's segment in the visual, visual line and visual block
        /// modes.
        vim_mode_visual,
        /// The vim mode's segment in replace mode.
        vim_mode_replace,
        /// The segment on vim's command line, for `:`, `/` and `?`.
        vim_mode_command,
        /// The label on every vim mode's segment.
        vim_mode_foreground,
        /// The brackets of an outermost pair, with `editor.bracket_pair_colors`.
        bracket_1,
        /// The brackets of a pair inside a `bracket_1` pair.
        bracket_2,
        /// The brackets of a pair inside a `bracket_2` pair. A pair inside
        /// this one takes `bracket_1` again.
        bracket_3,
        /// Behind a find or search match.
        find_match,
        /// Behind the other matches when one is the current match.
        find_match_other,
        /// Behind the symbol under the caret and its other uses.
        identifier_highlight,
        /// The gutter's lane beside rows an agent wrote.
        agent_lane,
        /// Behind the rows an agent's pending hunk replaces: the agent's soft
        /// ground.
        agent_row,
        /// The gutter's test-coverage strip beside rows a test run covered:
        /// not the git green (`change_added`), so a covered row doesn't read
        /// as an added one. A theme without it draws it in its
        /// `information` colour ([`COVERAGE_FALLBACKS`]).
        coverage_covered,
        /// The strip beside rows no test ran. Falls back to `change_deleted`.
        coverage_uncovered,
        /// The two dashes beside rows only some of whose branches ran.
        /// Falls back to `warning`.
        coverage_partial,
        /// Behind the fold chevron under the pointer.
        fold_hover,
        /// A stopped debug session's current line, the top frame's row: an
        /// opaque band in place of the cursor line. A theme without it
        /// draws the band in its `active_line` ([`DEBUG_FALLBACKS`]).
        debug_current_line,
        /// A caller frame's row, selected in the call stack: a band as
        /// `debug_current_line`'s. Falls back to `active_line`.
        debug_frame_line,
        /// An enabled breakpoint's glyph, verified or not, over the line
        /// numbers. Falls back to `error`.
        debug_breakpoint,
        /// A disabled breakpoint's glyph. Falls back to `gutter_foreground`.
        debug_breakpoint_disabled,
        /// The frame arrows over the line numbers and the current line's
        /// band's edge: the accent. Falls back to `cursor`.
        debug_frame_arrow,
        /// Behind code in another language than the text around it, with
        /// `editor.shade_embedded`: an injected fragment, as a Markdown
        /// fence's code or an HTML `<style>`'s, or a template language's
        /// islands, as Blade's `{{ }}`. Faint, the foreground at about
        /// 5% on light grounds and 10% on dark ones, so the text on it keeps
        /// its contrast.
        embedded_background,
        /// Behind the minimap.
        minimap_background,
        /// The minimap's slider over the visible rows.
        minimap_slider,
        /// The minimap's slider under the pointer.
        minimap_slider_hover,
        /// The minimap's slider while it's dragged.
        minimap_slider_active,
        /// The selection's mark in the minimap.
        minimap_selection,
        /// A find match's mark in the minimap.
        minimap_find_match,
        /// An error diagnostic's mark in the minimap.
        minimap_error,
        /// A warning diagnostic's mark in the minimap.
        minimap_warning,
        /// The minimap's mark by rows added since the git base.
        minimap_gutter_added,
        /// The minimap's mark by rows modified since the git base.
        minimap_gutter_modified,
        /// The minimap's mark where rows were deleted since the git base.
        minimap_gutter_deleted,
    }
}

/// The debugger's `[editor]` keys, each with the key whose colour a theme
/// that has an `[editor]` table without it draws it in, the theme's own
/// (or, if it lacks that too, the bundled palette's): its bands in its
/// cursor line, its breakpoints in its error colour, a disabled one in its
/// gutter's and its arrows in its cursor's
/// (`docs/design/design-system.md`, Debugger, Colour roles).
pub const DEBUG_FALLBACKS: &[(&str, &str)] = &[
    ("debug_current_line", "active_line"),
    ("debug_frame_line", "active_line"),
    ("debug_breakpoint", "error"),
    ("debug_breakpoint_disabled", "gutter_foreground"),
    ("debug_frame_arrow", "cursor"),
];

/// The test-coverage `[editor]` keys, each with the key whose colour a
/// theme that has an `[editor]` table without it draws it in, as
/// [`DEBUG_FALLBACKS`]: uncovered rows in its removed colour and partly
/// covered ones in its warning colour, as the design's failed and flaky
/// (`docs/design/design-system.md`, Signals). Covered rows take its
/// information colour, not its added one: the strip sits beside the git
/// bar, and a covered row must not read as an added one.
pub const COVERAGE_FALLBACKS: &[(&str, &str)] = &[
    ("coverage_covered", "information"),
    ("coverage_uncovered", "change_deleted"),
    ("coverage_partial", "warning"),
];

/// The `[syntax]` names of the TODO-comment badges, each a keyword's
/// colour. A theme that leaves one out has that badge in its kind's
/// diagnostic tint, not the bundled palette's colour for it.
const BADGE_NAMES: &[&str] = &[
    "comment.fixme",
    "comment.hack",
    "comment.note",
    "comment.perf",
    "comment.todo",
    "comment.warn",
];

/// Whether `table`, a `[syntax]` table, sets the dotted `name`: as a
/// quoted key, or through nested tables (`comment.todo = …` unquoted).
fn sets_name(table: &Table, name: &str) -> bool {
    if table.get(name).is_some_and(|value| !value.is_table()) {
        return true;
    }
    (name.match_indices('.')).any(|(at, _)| {
        let (head, rest) = (&name[..at], &name[at + 1..]);
        matches!(table.get(head), Some(Value::Table(inner)) if sets_name(inner, rest))
    })
}

/// The editor's colours: a theme's `[editor]` and `[syntax]` tables laid
/// over the bundled palette for its appearance.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorPalette {
    pub editor: EditorColors,
    /// Colours for highlight captures by dotted name, such as `keyword` or
    /// `function.macro`. A capture takes the colour of its longest listed
    /// prefix. The base's entries come first, then the theme's new ones in
    /// table order; no name appears twice.
    pub syntax: Vec<(String, Color)>,
    /// Font styles for highlight captures: [`MARKUP_STYLES`], then a
    /// theme's `[syntax_style]` table over them, by the same longest-prefix
    /// rule as `syntax`. No name appears twice.
    pub styles: Vec<(String, FontStyle)>,
    /// The terminal's colours: a theme's `[terminal]` table.
    pub terminal: TerminalColors,
}

/// A capture's font style: `"italic"`, `"cursive"`, `"bold"`,
/// `"strikethrough"` or several of them (`"bold italic"`) in a theme's
/// `[syntax_style]` table. Strikethrough is a line drawn through the text,
/// not a face. Cursive is its own style, apart from italic: it is drawn in
/// `editor.cursive_font_family` with `editor.cursive_font_features`, scaled to
/// the editor font's advance; drawn as italic when that family is unset or not
/// installed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FontStyle {
    pub italic: bool,
    /// Drawn in `editor.cursive_font_family` with
    /// `editor.cursive_font_features`, scaled to the editor font's advance;
    /// drawn as italic when that family is unset or not installed.
    pub cursive: bool,
    pub bold: bool,
    pub strikethrough: bool,
}

impl FontStyle {
    pub const ITALIC: FontStyle = FontStyle {
        italic: true,
        cursive: false,
        bold: false,
        strikethrough: false,
    };
    pub const CURSIVE: FontStyle = FontStyle {
        italic: false,
        cursive: true,
        bold: false,
        strikethrough: false,
    };
    pub const BOLD: FontStyle = FontStyle {
        italic: false,
        cursive: false,
        bold: true,
        strikethrough: false,
    };
    pub const STRIKETHROUGH: FontStyle = FontStyle {
        italic: false,
        cursive: false,
        bold: false,
        strikethrough: true,
    };
}

impl FontStyle {
    /// Both styles at once: each face or line either has.
    pub fn union(self, other: FontStyle) -> FontStyle {
        FontStyle {
            italic: self.italic || other.italic,
            cursive: self.cursive || other.cursive,
            bold: self.bold || other.bold,
            strikethrough: self.strikethrough || other.strikethrough,
        }
    }
}

/// The font styles every theme starts from, as markup means them: strong
/// text bold, emphasis italic, headings bold and struck text struck
/// through, in Markdown and in doc comments' Markdown. A theme's
/// `[syntax_style]` can set any of them otherwise, by its exact name
/// (`"markup.strong" = "normal"`). One it leaves a doc comment's emphasis to
/// adds its face to the doc comment's style ([`DOC_EMPHASIS`]).
pub const MARKUP_STYLES: [(&str, FontStyle); 7] = [
    ("comment.documentation.italic", FontStyle::ITALIC),
    (
        "comment.documentation.strikethrough",
        FontStyle::STRIKETHROUGH,
    ),
    ("comment.documentation.strong", FontStyle::BOLD),
    ("markup.heading", FontStyle::BOLD),
    ("markup.italic", FontStyle::ITALIC),
    ("markup.strikethrough", FontStyle::STRIKETHROUGH),
    ("markup.strong", FontStyle::BOLD),
];

/// The doc comments' emphasis: drawn in the comment's colour, in the
/// comment's style with markup's face for it added, so bold text in an
/// italic comment is bold italic. A theme that sets one in its
/// `[syntax_style]` gets that style alone.
pub const DOC_EMPHASIS: [&str; 3] = [
    "comment.documentation.italic",
    "comment.documentation.strikethrough",
    "comment.documentation.strong",
];

/// [`MARKUP_STYLES`], as a palette lists them.
fn markup_styles() -> Vec<(String, FontStyle)> {
    (MARKUP_STYLES.iter())
        .map(|&(name, style)| (name.to_owned(), style))
        .collect()
}

impl std::str::FromStr for FontStyle {
    type Err = String;

    /// Words separated by spaces, each `italic`, `cursive`, `bold` or
    /// `strikethrough`; `normal` alone is no style.
    fn from_str(text: &str) -> Result<Self, String> {
        let mut style = FontStyle::default();
        for word in text.split_whitespace() {
            match word {
                "italic" => style.italic = true,
                "cursive" => style.cursive = true,
                "bold" => style.bold = true,
                "strikethrough" => style.strikethrough = true,
                "normal" => {}
                _ => {
                    return Err(
                        kiln_l10n::tr!("config-theme-not-font-style", found = word).to_string()
                    );
                }
            }
        }
        Ok(style)
    }
}

/// The terminal's colours: a theme's `[terminal]` table, whose keys are
/// `ansi_0` … `ansi_15`, `foreground`, `background` and `cursor`. A theme
/// that leaves the ANSI colours out gets the bundled palette's (xterm's hues
/// for its appearance); one that leaves out the other three draws them in the
/// editor's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalColors {
    /// ANSI colours 0–15.
    pub ansi: [Color; 16],
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    pub cursor: Option<Color>,
}

impl TerminalColors {
    /// Every key, in order.
    pub const KEYS: &[&str] = &[
        "ansi_0",
        "ansi_1",
        "ansi_2",
        "ansi_3",
        "ansi_4",
        "ansi_5",
        "ansi_6",
        "ansi_7",
        "ansi_8",
        "ansi_9",
        "ansi_10",
        "ansi_11",
        "ansi_12",
        "ansi_13",
        "ansi_14",
        "ansi_15",
        "foreground",
        "background",
        "cursor",
    ];

    fn set(&mut self, key: &str, color: Color) -> bool {
        if let Some(index) = key.strip_prefix("ansi_") {
            return match index.parse::<usize>() {
                Ok(number) if number < 16 && number.to_string() == index => {
                    self.ansi[number] = color;
                    true
                }
                _ => false,
            };
        }
        match key {
            "foreground" => self.foreground = Some(color),
            "background" => self.background = Some(color),
            "cursor" => self.cursor = Some(color),
            _ => return false,
        }
        true
    }
}

static FASTEDIT_DARK: LazyLock<EditorPalette> =
    LazyLock::new(|| bundled("yohen.toml", include_str!("../themes/yohen.toml")));

static FASTEDIT_LIGHT: LazyLock<EditorPalette> =
    LazyLock::new(|| bundled("hakuji.toml", include_str!("../themes/hakuji.toml")));

/// A bundled palette, from its file's tables alone.
fn bundled(file_name: &str, source: &str) -> EditorPalette {
    let (file, diagnostics) = ThemeFile::parse(Path::new(file_name), source, EXTENSIONS);
    debug_assert_eq!(diagnostics, [], "the bundled palette has problems");
    let file = file.unwrap_or_default();
    let mut palette = EditorPalette {
        styles: markup_styles(),
        ..EditorPalette::default()
    };
    let warnings = palette.overlay(
        file.extensions.get("editor"),
        file.extensions.get("syntax"),
        file.extensions.get("syntax_style"),
        file.extensions.get("terminal"),
    );
    debug_assert_eq!(
        warnings,
        [] as [String; 0],
        "the bundled palette has problems"
    );
    palette
}

impl EditorPalette {
    /// The bundled dark palette: Yohen's, Tenmoku's default dark theme.
    pub fn fastedit_dark() -> &'static EditorPalette {
        &FASTEDIT_DARK
    }

    /// The bundled light palette: Hakuji's, Tenmoku's default light theme.
    pub fn fastedit_light() -> &'static EditorPalette {
        &FASTEDIT_LIGHT
    }

    /// The bundled palette for `appearance`.
    pub fn bundled(appearance: Appearance) -> &'static EditorPalette {
        match appearance {
            Appearance::Dark => Self::fastedit_dark(),
            Appearance::Light => Self::fastedit_light(),
        }
    }

    /// The bundled palette for `theme`'s appearance, with its `editor` and
    /// `syntax` tables laid over it. A key that isn't a colour key or a
    /// capture name, or a value that isn't a colour, is left out with a
    /// warning naming its dotted key. The tables carry no line numbers, so
    /// the warnings don't either. A theme at [`Contrast::High`] gets the
    /// palette's high-contrast pass ([`EditorPalette::high_contrast`]).
    ///
    /// A theme with an `[editor]` table of its own has three kinds of colour
    /// follow its own rather than the bundled palette's when it leaves them
    /// out: the debugger's keys take its colours [`DEBUG_FALLBACKS`] names,
    /// the test-coverage keys those [`COVERAGE_FALLBACKS`] names,
    /// and a TODO-comment badge ([`BADGE_NAMES`]) its `[syntax]` table
    /// doesn't name is left unlisted, so it's drawn in its kind's
    /// diagnostic tint, the theme's. A theme without the table, as Kiln's
    /// own, draws the editor in the bundled palette, these colours too.
    pub fn for_theme(theme: &ThemeData) -> (EditorPalette, Vec<String>) {
        let mut palette = Self::bundled(theme.appearance).clone();
        // Font styles are a theme's own: without a `[syntax_style]` a theme
        // has the markup's alone, not the bundled palette's others.
        palette.styles = markup_styles();
        let syntax = theme.extension("syntax");
        let editor = theme.extension("editor");
        if editor.is_some() {
            palette.syntax.retain(|(name, _)| {
                !BADGE_NAMES.contains(&name.as_str())
                    || syntax.is_some_and(|syntax| sets_name(syntax, name))
            });
        }
        let warnings = palette.overlay(
            editor,
            syntax,
            theme.extension("syntax_style"),
            theme.extension("terminal"),
        );
        if theme.contrast == Contrast::High {
            palette.high_contrast();
        }
        for (key, fallback) in DEBUG_FALLBACKS.iter().chain(COVERAGE_FALLBACKS) {
            if editor.is_some_and(|editor| !editor.contains_key(*key))
                && let Some(color) = palette.editor.get(fallback)
                && let Some(slot) = palette.editor.get_mut(key)
            {
                *slot = color;
            }
        }
        (palette, warnings)
    }

    /// The editor's half of the high-contrast pass (kiln's
    /// [`kiln_core::theme::high_contrast`] is the chrome's): the gutter's
    /// colour, which draws the line numbers, inlay hints, ghost text and the
    /// popovers' quieter text, and the caret line's number, each at least
    /// [`HIGH_CONTRAST_TEXT`] against every ground they're drawn on
    /// ([`EditorPalette::text_grounds`]), as the chrome's muted text is.
    /// First the backgrounds that colour lies on over another (the caret's
    /// line, the selection a completion row has, a diff's filler, sticky
    /// scroll's hover), and the embedded code's, which the code's text lies
    /// on, are brought down, by alpha, to where text can still
    /// reach that on them ([`room_for_text`]), as the chrome's selected
    /// rows are: a mid-tone selection, as Monokai's, can't host it.
    pub fn high_contrast(&mut self) {
        let editor = &mut self.editor;
        let background = over(editor.background, Color::rgb(0));
        let popover = over(editor.popover_background, background);
        let sticky = over(editor.sticky_scroll_background, background);
        editor.active_line = room_for_text(editor.active_line, &[background], HIGH_CONTRAST_TEXT);
        editor.selection = room_for_text(editor.selection, &[popover], HIGH_CONTRAST_TEXT);
        editor.diff_filler = room_for_text(editor.diff_filler, &[background], HIGH_CONTRAST_TEXT);
        editor.embedded_background = room_for_text(
            editor.embedded_background,
            &[background],
            HIGH_CONTRAST_TEXT,
        );
        let filler = over(editor.diff_filler, background);
        editor.sticky_scroll_hover = room_for_text(
            editor.sticky_scroll_hover,
            &[sticky, filler],
            HIGH_CONTRAST_TEXT,
        );
        let grounds = self.text_grounds();
        let editor = &mut self.editor;
        editor.gutter_foreground = at_least(editor.gutter_foreground, &grounds, HIGH_CONTRAST_TEXT);
        editor.gutter_active_foreground = at_least(
            editor.gutter_active_foreground,
            &grounds,
            HIGH_CONTRAST_TEXT,
        );
    }

    /// What the gutter's colour is drawn on, each as it looks over the
    /// editor's background: the background; the caret's line; the popover
    /// surface (an inlay hint's pill, hover, signature help, which-key) and
    /// a selected row on it (a completion's detail and kind); sticky
    /// scroll's band, plain and under the pointer (a pinned header's line
    /// number); and a diff view's filler, plain and under the pointer (its
    /// hunk headers and hidden-lines labels).
    pub fn text_grounds(&self) -> [Color; 8] {
        let editor = &self.editor;
        let background = over(editor.background, Color::rgb(0));
        let popover = over(editor.popover_background, background);
        let sticky = over(editor.sticky_scroll_background, background);
        let filler = over(editor.diff_filler, background);
        [
            background,
            over(editor.active_line, background),
            popover,
            over(editor.selection, popover),
            sticky,
            over(editor.sticky_scroll_hover, sticky),
            filler,
            over(editor.sticky_scroll_hover, filler),
        ]
    }

    /// The colour listed for the capture named exactly `name`.
    pub fn syntax_color(&self, name: &str) -> Option<Color> {
        self.syntax
            .iter()
            .find(|(capture, _)| capture == name)
            .map(|&(_, color)| color)
    }

    /// The style listed for the capture named exactly `name`.
    pub fn syntax_style(&self, name: &str) -> Option<FontStyle> {
        self.styles
            .iter()
            .find(|(capture, _)| capture == name)
            .map(|&(_, style)| style)
    }

    /// The style of `capture` by the longest listed prefix, as the editor
    /// resolves it: with `comment` and `comment.todo` listed,
    /// `comment.documentation` takes `comment`'s.
    pub fn style_for(&self, capture: &str) -> Option<FontStyle> {
        self.styles
            .iter()
            .filter(|(prefix, _)| {
                capture == prefix
                    || capture
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.starts_with('.'))
            })
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|&(_, style)| style)
    }

    /// Lays `editor`, `syntax`, `syntax_style` and `terminal` tables over the palette,
    /// returning the warnings.
    fn overlay(
        &mut self,
        editor: Option<&Table>,
        syntax: Option<&Table>,
        syntax_style: Option<&Table>,
        terminal: Option<&Table>,
    ) -> Vec<String> {
        let mut warnings = Vec::new();
        for (key, value) in terminal.into_iter().flatten() {
            let dotted = ["terminal", key].join(".");
            match color(value) {
                Err(message) => warnings.push(key_problem(&dotted, message)),
                Ok(color) => {
                    if !self.terminal.set(key, color) {
                        warnings.push(unknown_key(dotted));
                    }
                }
            }
        }
        for (key, value) in editor.into_iter().flatten() {
            let dotted = ["editor", key].join(".");
            match self.editor.get_mut(key) {
                None => warnings.push(unknown_key(dotted)),
                Some(slot) => match color(value) {
                    Ok(color) => *slot = color,
                    Err(message) => warnings.push(key_problem(&dotted, message)),
                },
            }
        }
        if let Some(syntax) = syntax {
            let mut path = Vec::new();
            self.syntax_colors(syntax, &mut path, &mut warnings);
        }
        if let Some(styles) = syntax_style {
            let mut path = Vec::new();
            self.syntax_styles(styles, &mut path, &mut warnings);
        }
        self.doc_emphasis(syntax_style);
        warnings
    }

    /// Adds the doc comment's style to each [`DOC_EMPHASIS`] name that
    /// `syntax_style`, a theme's table, doesn't set.
    fn doc_emphasis(&mut self, syntax_style: Option<&Table>) {
        let comment = self.style_for("comment.documentation").unwrap_or_default();
        for name in DOC_EMPHASIS {
            if syntax_style.is_some_and(|table| sets_name(table, name)) {
                continue;
            }
            if let Some((_, style)) = self.styles.iter_mut().find(|(capture, _)| capture == name) {
                *style = style.union(comment);
            }
        }
    }

    /// Sets the `[syntax_style]` table's font styles, with nested tables as
    /// in [`EditorPalette::syntax_colors`].
    fn syntax_styles(&mut self, table: &Table, path: &mut Vec<String>, warnings: &mut Vec<String>) {
        for (key, value) in table {
            path.push(key.clone());
            let name = path.join(".");
            if !is_capture_name(&name) {
                let name = name.clone();
                warnings
                    .push(kiln_l10n::tr!("config-theme-not-capture-name", name = name).to_string());
            } else if let Value::Table(table) = value {
                self.syntax_styles(table, path, warnings);
            } else {
                let style = match value {
                    Value::String(text) => text.parse::<FontStyle>(),
                    _ => Err(kiln_l10n::tr!(
                        "config-theme-not-font-style",
                        found = value.type_str()
                    )
                    .to_string()),
                };
                match style {
                    Ok(style) => match self.styles.iter_mut().find(|(capture, _)| *capture == name)
                    {
                        Some((_, slot)) => *slot = style,
                        None => self.styles.push((name, style)),
                    },
                    Err(message) => warnings.push(key_problem(
                        &["syntax_style", name.as_str()].join("."),
                        message,
                    )),
                }
            }
            path.pop();
        }
    }

    /// Sets the `[syntax]` table's colours. A nested table, as an unquoted
    /// `function.macro = …` makes, is a group of dotted names.
    fn syntax_colors(&mut self, table: &Table, path: &mut Vec<String>, warnings: &mut Vec<String>) {
        for (key, value) in table {
            path.push(key.clone());
            let name = path.join(".");
            if !is_capture_name(&name) {
                let name = name.clone();
                warnings
                    .push(kiln_l10n::tr!("config-theme-not-capture-name", name = name).to_string());
            } else if let Value::Table(table) = value {
                self.syntax_colors(table, path, warnings);
            } else {
                match color(value) {
                    Ok(color) => match self.syntax.iter_mut().find(|(capture, _)| *capture == name)
                    {
                        Some((_, slot)) => *slot = color,
                        None => self.syntax.push((name, color)),
                    },
                    Err(message) => {
                        warnings.push(key_problem(&["syntax", name.as_str()].join("."), message))
                    }
                }
            }
            path.pop();
        }
    }
}

/// `key`'s `problem`, as a warning.
fn key_problem(key: &str, problem: String) -> String {
    kiln_l10n::tr!("config-theme-key-problem", key = key, problem = problem).to_string()
}

/// The warning for `key`, which no colour has.
fn unknown_key(key: String) -> String {
    kiln_l10n::tr!("config-theme-unknown-key", key = key).to_string()
}

/// Dot-separated non-empty segments of `[a-z0-9_]`.
fn is_capture_name(name: &str) -> bool {
    name.split('.').all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))
    })
}

fn color(value: &Value) -> Result<Color, String> {
    match value {
        Value::String(text) => text.parse(),
        _ => Err(kiln_l10n::tr!("config-theme-not-colour", found = value.type_str()).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use kiln_core::theme::{
        Contrast, HIGH_CONTRAST_FAINT, HIGH_CONTRAST_TEXT, ThemeData, Tokens, contrast_ratio, over,
    };

    use super::{Color, EditorPalette};
    use crate::themes::bundled_themes;

    /// Every theme Tenmoku ships, as kiln resolves it.
    fn shipped() -> Vec<(&'static str, ThemeData)> {
        (bundled_themes().iter())
            .map(|theme| (theme.title, ThemeData::from_file(&theme.file())))
            .collect()
    }

    /// The least contrast `text` has drawn over each of `grounds`, with
    /// the ground it's least on.
    fn least(text: Color, grounds: &[(String, Color)]) -> (f32, String) {
        (grounds.iter())
            .map(|(name, ground)| (contrast_ratio(over(text, *ground), *ground), name.clone()))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("grounds")
    }

    /// The chrome's grounds, worked out here: the surfaces over the
    /// background, and each hovered or selected row over each surface.
    fn chrome_grounds(tokens: &Tokens) -> Vec<(String, Color)> {
        let background = over(tokens.surface.background, Color::rgb(0));
        let surfaces = [
            ("background", background),
            ("panel", over(tokens.surface.panel, background)),
            ("chrome", over(tokens.surface.chrome, background)),
            ("raised", over(tokens.surface.raised, background)),
        ];
        let rows = [
            ("state.hover", tokens.state.hover),
            ("state.selected", tokens.state.selected),
            ("state.selected_inactive", tokens.state.selected_inactive),
            ("list.row_hover", tokens.list.row_hover),
            ("list.row_selected", tokens.list.row_selected),
            (
                "list.row_selected_inactive",
                tokens.list.row_selected_inactive,
            ),
        ];
        let mut grounds: Vec<(String, Color)> = (surfaces.iter())
            .map(|&(name, color)| (name.to_owned(), color))
            .collect();
        for (row, color) in rows {
            for (surface, under) in surfaces {
                grounds.push((format!("{row} over {surface}"), over(color, under)));
            }
        }
        grounds
    }

    /// The chrome's token rule (kiln's `high_contrast`, tested in full in
    /// kiln-ui's theme_tokens) holds for Tenmoku's themes too, whose
    /// surfaces, rows and muted text kiln's tests can't see.
    #[test]
    fn high_contrast_tokens_hold_for_every_shipped_theme() {
        for (name, theme) in shipped() {
            let high = theme.high_contrast();
            let tokens = &high.tokens;
            let grounds = chrome_grounds(tokens);
            let (muted, on) = least(tokens.text.muted, &grounds);
            assert!(
                muted >= HIGH_CONTRAST_TEXT,
                "{name}: muted {muted:.2}:1 on {on}"
            );
            let (faint, on) = least(tokens.text.faint, &grounds);
            assert!(
                faint >= HIGH_CONTRAST_FAINT,
                "{name}: faint {faint:.2}:1 on {on}"
            );
            let (primary, on) = least(tokens.text.primary, &grounds);
            assert!(
                primary >= muted - 0.01,
                "{name}: primary {primary:.2}:1 on {on}"
            );
            assert_eq!(tokens.state.focus_ring.a(), 0xff, "{name}");
            assert_eq!(tokens.list.row_focus_border.a(), 0xff, "{name}");
            let background = &grounds[..1];
            for border in [
                tokens.border.default,
                tokens.border.subtle,
                tokens.border.control,
            ] {
                let (strength, _) = least(border, background);
                assert!(
                    strength >= least(tokens.text.muted, background).0 - 0.01,
                    "{name}: border {border} {strength:.2}:1"
                );
            }
        }
    }

    /// The editor's grounds for the gutter's colour, worked out here from
    /// what draws it (`gutter_foreground` in fe-gpui): line numbers, ghost
    /// text and lenses on the background and the caret's line; inlay pills,
    /// hover, signature help and which-key on the popover surface; a
    /// completion's detail and kind on its selected row (`selection` over the
    /// popover); sticky scroll's line numbers on its band, plain and hovered;
    /// a diff view's hunk headers and hidden-lines labels on its filler, and
    /// their chevrons hovered.
    fn editor_grounds(palette: &EditorPalette) -> Vec<(String, Color)> {
        let editor = &palette.editor;
        let background = over(editor.background, Color::rgb(0));
        let popover = over(editor.popover_background, background);
        let sticky = over(editor.sticky_scroll_background, background);
        let filler = over(editor.diff_filler, background);
        [
            ("background", background),
            ("active_line", over(editor.active_line, background)),
            ("popover_background", popover),
            ("selection over popover", over(editor.selection, popover)),
            ("sticky_scroll_background", sticky),
            (
                "sticky_scroll_hover",
                over(editor.sticky_scroll_hover, sticky),
            ),
            ("diff_filler", filler),
            (
                "sticky_scroll_hover over diff_filler",
                over(editor.sticky_scroll_hover, filler),
            ),
        ]
        .map(|(name, color)| (name.to_owned(), color))
        .to_vec()
    }

    /// The editor's half: the gutter's colour (line numbers, inlay hints,
    /// ghost text) and the caret line's number read at 7:1 on every ground
    /// they're drawn on, in every shipped theme; normal contrast leaves the
    /// palette as the theme has it.
    #[test]
    fn high_contrast_editor_palette_for_every_shipped_theme() {
        for (name, theme) in shipped() {
            let (normal, _) = EditorPalette::for_theme(&theme);
            let high_theme = theme.high_contrast();
            assert_eq!(high_theme.contrast, Contrast::High);
            let (high, warnings) = EditorPalette::for_theme(&high_theme);
            assert_eq!(warnings, [] as [String; 0], "{name}");
            let grounds = editor_grounds(&high);
            for (key, before, after) in [
                (
                    "gutter_foreground",
                    normal.editor.gutter_foreground,
                    high.editor.gutter_foreground,
                ),
                (
                    "gutter_active_foreground",
                    normal.editor.gutter_active_foreground,
                    high.editor.gutter_active_foreground,
                ),
            ] {
                let (ratio, on) = least(after, &grounds);
                assert!(
                    ratio >= HIGH_CONTRAST_TEXT,
                    "{name}: {key} {ratio:.2}:1 on {on}"
                );
                assert!(ratio >= least(before, &grounds).0 - 0.01, "{name}: {key}");
                assert_eq!(after.a(), 0xff, "{name}: {key}");
            }
            // The backgrounds under it keep their colour, at no more alpha
            // than they had, and leave room for 7:1 text; nothing else in
            // the palette moves.
            let mut expected = high.clone();
            expected.editor.gutter_foreground = normal.editor.gutter_foreground;
            expected.editor.gutter_active_foreground = normal.editor.gutter_active_foreground;
            let editor = |palette: &EditorPalette, key| palette.editor.get(key).expect("a key");
            for key in [
                "active_line",
                "selection",
                "diff_filler",
                "sticky_scroll_hover",
                "embedded_background",
            ] {
                let (before, after) = (editor(&normal, key), editor(&high, key));
                assert_eq!(
                    after.with_alpha(0xff),
                    before.with_alpha(0xff),
                    "{name}: {key}"
                );
                assert!(after.a() <= before.a(), "{name}: {key}");
                if after != before {
                    let grounds: Vec<_> = grounds.iter().map(|(_, color)| *color).collect();
                    let room = kiln_core::theme::least_contrast;
                    let (white, black) = (Color::rgb(0xffffff), Color::rgb(0));
                    assert!(
                        room(white, &grounds).max(room(black, &grounds)) >= HIGH_CONTRAST_TEXT,
                        "{name}: {key}"
                    );
                }
                *expected.editor.get_mut(key).expect("a key") = before;
            }
            assert_eq!(expected, normal, "{name}");
        }
    }
}
