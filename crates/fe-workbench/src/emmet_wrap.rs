//! Emmet: Wrap with Abbreviation (`emmet.wrap_with_abbreviation`): the
//! selection, or with none the caret's line (its text, trimmed), wrapped in
//! an abbreviation typed in a prompt, a [`Picker`] in the modal layer.
//!
//! - The prompt's status previews the first line of what the abbreviation
//!   makes around a placeholder (`p` is `<p>…</p>`), or says why it doesn't
//!   parse. Enter wraps through the snippet engine, in one undo step, and is
//!   refused, the prompt staying open, while it doesn't parse. Escape leaves
//!   the text alone.
//! - The selected text goes where [`fe_emmet::wrap`] puts it, its rows'
//!   common indentation removed (the engine adds the row's back); a
//!   repeated element (`li*`) takes one line each.
//! - It says so, and opens nothing, in a read-only editor, with more than one
//!   selection, with nothing to wrap, or where Emmet writes CSS or nothing
//!   ([`syntax_at`]).

use std::ops::Range;

use fe_buffer::Version;
use fe_config::settings::EmmetSettings;
use fe_editor::snippet::Snippet;
use fe_emmet::{Options, SelfClosing, Syntax};
use fe_gpui::EditorView;
use gpui::{
    AnyElement, App, AppContext as _, Context, Focusable as _, IntoElement as _,
    ParentElement as _, SharedString, WeakEntity, Window, div,
};
use kiln_l10n::{text, tr};
use kiln_shell::ModalId;

use crate::{
    Workbench,
    emmet::{settings_of, syntax_around},
    picker::{Picker, PickerDelegate},
    workbench::toast::{self, Toast},
};

/// The prompt's id in the modal layer.
pub(crate) const EMMET_WRAP: ModalId = ModalId("emmet_wrap");

/// What the preview wraps.
const PLACEHOLDER: &str = "…";

/// The most chars of an error the status shows.
const MAX_ERROR: usize = 80;

/// What's wrapped: the bytes `range` of the editor's text, as `lines`.
struct Target {
    range: Range<usize>,
    lines: Vec<String>,
    syntax: Syntax,
    /// The buffer's version it was read at.
    version: Version,
}

/// The prompt's delegate.
pub(crate) struct EmmetWrapPicker {
    editor: WeakEntity<EditorView>,
    range: Range<usize>,
    lines: Vec<String>,
    version: Version,
    options: Options,
    abbreviation: String,
    /// The first line of the preview, or why there is none.
    preview: Result<String, String>,
}

impl EmmetWrapPicker {
    fn focus_editor(&self, window: &mut Window, cx: &mut App) {
        if let Some(editor) = self.editor.upgrade() {
            window.focus(&editor.focus_handle(cx), cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn status_text(&self) -> String {
        self.status().unwrap_or_default().to_string()
    }
}

/// `text` as far as its first row, cut at `max` chars.
fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_owned(),
    }
}

impl PickerDelegate for EmmetWrapPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.abbreviation = query.trim().to_owned();
        self.preview = if self.abbreviation.is_empty() {
            Err(String::new())
        } else {
            // The text itself is expanded too, so what it makes too much of
            // is said now, not at Enter.
            let lines: Vec<&str> = self.lines.iter().map(String::as_str).collect();
            let wrapped = fe_emmet::wrap(&self.abbreviation, &lines, &self.options);
            match wrapped
                .and_then(|_| fe_emmet::wrap(&self.abbreviation, &[PLACEHOLDER], &self.options))
            {
                Ok(expansion) => Ok(first_line(
                    Snippet::parse(&expansion.snippet).text(),
                    MAX_ERROR,
                )),
                Err(error) => Err(first_line(&error.to_string(), MAX_ERROR)),
            }
        };
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    /// One row while the abbreviation parses, which Enter confirms.
    fn match_count(&self) -> usize {
        usize::from(self.preview.is_ok())
    }

    fn match_id(&self, _: usize) -> SharedString {
        self.abbreviation.clone().into()
    }

    fn render_match(&self, _: usize, _: bool, _: &App) -> AnyElement {
        div().child(self.abbreviation.clone()).into_any_element()
    }

    fn match_label(&self, _: usize, _: &App) -> SharedString {
        self.abbreviation.clone().into()
    }

    /// Wraps the text in the abbreviation, the caret at the first stop, and
    /// focuses the editor. Stays open, saying why, if it doesn't expand; a
    /// buffer changed since the prompt opened is left alone, and the prompt
    /// closes.
    fn confirm(&mut self, _: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let lines: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        let expansion = match fe_emmet::wrap(&self.abbreviation, &lines, &self.options) {
            Ok(expansion) => expansion,
            Err(error) => {
                let message = tr!(
                    "workbench-editor-emmet-wrap-failed",
                    error = error.to_string()
                );
                toast::show(cx, Toast::info(message));
                return false;
            }
        };
        if let Some(editor) = self.editor.upgrade() {
            let snippet = Snippet::parse(&expansion.snippet);
            let range = self.range.clone();
            let version = self.version;
            let applied = editor.update(cx, |view, cx| {
                if view.model().snapshot().version() != version {
                    return false;
                }
                view.insert_snippet(range, &snippet, cx);
                true
            });
            if !applied {
                toast::show(cx, Toast::info(tr!("workbench-editor-emmet-wrap-stale")));
            }
        }
        self.focus_editor(window, cx);
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.focus_editor(window, cx);
    }

    fn status(&self) -> Option<SharedString> {
        Some(match &self.preview {
            Ok(line) => line.clone().into(),
            Err(error) => error.clone().into(),
        })
    }
}

/// The text `editor` would wrap, and in what syntax; or what to tell the
/// user it can't be.
fn target(view: &EditorView, settings: &EmmetSettings) -> Result<Target, SharedString> {
    if view.is_read_only() {
        return Err(tr!("workbench-editor-emmet-wrap-read-only"));
    }
    let model = view.model();
    let selections = model.selections();
    let [selection] = &selections[..] else {
        return Err(tr!("workbench-editor-emmet-wrap-multiple"));
    };
    let text = model.text();
    let version = model.snapshot().version();
    let mut range = selection.range.clone();
    if range.is_empty() {
        // The caret's line, its text trimmed.
        let row = text.offset_to_point(range.start).row;
        let start = text.row_start(row);
        let line = text.slice_to_string(start..start + text.row_len(row) as usize);
        let lead = line.len() - line.trim_start().len();
        range = start + lead..start + lead + line.trim().len();
    } else {
        // A selection of whole rows doesn't wrap the break that ends it.
        let chosen = text.slice_to_string(range.clone());
        let cut = if chosen.ends_with("\r\n") {
            2
        } else {
            usize::from(chosen.ends_with('\n'))
        };
        range.end -= cut;
    }
    let chosen = text.slice_to_string(range.clone());
    if chosen.trim().is_empty() {
        return Err(tr!("workbench-editor-emmet-wrap-nothing"));
    }
    let syntax = match syntax_around(view, range.clone(), settings) {
        Some(syntax @ (Syntax::Html | Syntax::Jsx)) => syntax,
        _ => return Err(tr!("workbench-editor-emmet-wrap-nowhere")),
    };
    // The rows' common indentation (spaces and tabs, as the snippet engine
    // reads it) goes, the engine adding the row's back. The first row counts
    // only if the text starts it; the text then starts after what's cut.
    let starts_row = text.row_start(text.offset_to_point(range.start).row) == range.start;
    let rows: Vec<&str> = chosen.split('\n').collect();
    let indent = |row: &str| row.len() - row.trim_start_matches([' ', '\t']).len();
    let common = (rows.iter().enumerate())
        .filter(|(ix, row)| (*ix > 0 || starts_row) && !row.trim().is_empty())
        .map(|(_, row)| indent(row))
        .min()
        .unwrap_or(0);
    let lines = (rows.iter().enumerate())
        .map(|(ix, row)| {
            let cut = if ix == 0 && !starts_row {
                0
            } else {
                common.min(indent(row))
            };
            row[cut..].trim_end_matches('\r').to_owned()
        })
        .collect();
    if starts_row {
        range.start += common.min(indent(rows[0]));
    }
    Ok(Target {
        range,
        lines,
        syntax,
        version,
    })
}

impl Workbench {
    /// Emmet: Wrap with Abbreviation: see the module docs.
    pub(crate) fn emmet_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx).cloned() else {
            return;
        };
        let settings = settings_of(Some(cx.entity_id()), cx);
        let target = target(editor.read(cx), &settings);
        let target = match target {
            Ok(target) => target,
            Err(message) => {
                Workbench::notify(cx, log::Level::Info, message.into(), None);
                return;
            }
        };
        self.dismiss_palette(window, cx);
        let delegate = EmmetWrapPicker {
            editor: editor.downgrade(),
            range: target.range,
            lines: target.lines,
            version: target.version,
            options: Options {
                syntax: target.syntax,
                self_closing: SelfClosing::Html,
            },
            abbreviation: String::new(),
            preview: Err(String::new()),
        };
        let placeholder = text!("workbench-editor-emmet-wrap-placeholder");
        let picker = cx.new(|cx| Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx));
        self.show_snippet_modal(EMMET_WRAP, picker, window, cx);
    }
}
