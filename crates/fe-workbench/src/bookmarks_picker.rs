//! Go to Bookmark… (`bookmarks.list`, T2522): a [`Picker`] over the
//! project's bookmarks ([`crate::bookmarks`]), in path then line order, as
//! Next Bookmark visits them.
//!
//! Each row is the bookmark's name, else its line's text, then `path:line`
//! dimmed; a bookmark whose file is gone from the disk is dimmed whole and
//! says "(deleted)", as the harpoon list and the Bookmarks view show a
//! missing file. Lines are the active editor's buffer's for its file, and
//! the first open buffer's (or the disk's) for the rest, as the Bookmarks
//! view lists them. Rows match the query by subsequence over the name, the
//! path and the line's text, ignoring case: the pickers' matching
//! ([`FilteredRows`]).
//!
//! Moving the selection onto a bookmark in the active editor's file
//! previews it there as the symbol picker previews a symbol
//! ([`RowPreview`]); one in another file previews nothing, as previewing it
//! would open that file. Dismissing puts the scroll and the folds back.
//! Enter opens the file at the bookmark's line
//! ([`Workbench::open_document_at`]), a jump that back returns from; a
//! file gone from the disk is said, its row dimmed, and the picker stays.

use std::path::{Path, PathBuf};

use fe_ui::{HighlightedLabel, char_ranges};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use kiln_l10n::{text, tr};
use kiln_shell::FilteredRows;

use crate::{
    Workbench,
    bookmarks::Bookmark,
    picker::{Picker, PickerDelegate},
    workbench::buffer_lines_picker::RowPreview,
    workbench::{Palette, toast::Toast},
};

/// A bookmark as a row.
#[derive(Clone)]
struct Row {
    bookmark: Bookmark,
    /// Its file, absolute.
    path: PathBuf,
    /// Its name, else its line's text: what the row shows first.
    label: String,
    /// `path:line`, dimmed after the label.
    at: String,
    /// What the query matches: the label, the path, then a named one's
    /// line's text.
    matched: String,
}

impl Row {
    fn new(bookmark: Bookmark, root: &Path) -> Self {
        let file = bookmark.path.display().to_string();
        let label = (bookmark.name.clone()).unwrap_or_else(|| bookmark.text.clone());
        let mut matched = label.clone();
        matched.push(' ');
        matched.push_str(&file);
        if bookmark.name.is_some() {
            matched.push(' ');
            matched.push_str(&bookmark.text);
        }
        Self {
            path: root.join(&bookmark.path),
            at: format!("{file}:{}", bookmark.line),
            label,
            matched,
            bookmark,
        }
    }
}

pub(crate) struct BookmarksPicker {
    workbench: WeakEntity<Workbench>,
    /// No folder is open, or it's remote: no bookmarks.
    no_root: bool,
    preview: RowPreview,
    /// The active editor's file as it opened, from the root: the one
    /// previews show in.
    previewed_path: Option<PathBuf>,
    /// The rows, those matching the query each with the chars of
    /// `matched` it matched.
    rows: FilteredRows<Row>,
    query: String,
    /// Focused before it opened, and again once it's dismissed.
    previous_focus: Option<FocusHandle>,
    _follows: Option<Subscription>,
}

impl BookmarksPicker {
    /// Lists the bookmarks of `workbench`'s root, previewing in its active
    /// editor.
    fn new(
        workbench: &Workbench,
        previous_focus: Option<FocusHandle>,
        cx: &mut Context<Workbench>,
    ) -> Self {
        let store = workbench.bookmark_store(cx);
        let mut picker = Self {
            workbench: cx.entity().downgrade(),
            no_root: store.is_none(),
            preview: RowPreview::new(None),
            previewed_path: None,
            rows: FilteredRows::default(),
            query: String::new(),
            previous_focus,
            _follows: None,
        };
        let Some(store) = store else {
            return picker;
        };
        let (bookmarks, here) = workbench.bookmarks_from_caret(&store, cx);
        let root = store.read(cx).root().to_owned();
        let mut rows: Vec<Row> = Vec::with_capacity(bookmarks.len());
        for mut bookmark in bookmarks {
            bookmark.missing = match rows.last() {
                Some(last) if last.bookmark.path == bookmark.path => last.bookmark.missing,
                _ => !root.join(&bookmark.path).exists(),
            };
            rows.push(Row::new(bookmark, &root));
        }
        picker.rows.set_rows(rows);
        if let Some((path, _)) = here {
            let editor = workbench.active_editor(cx).map(Entity::downgrade);
            picker.previewed_path = Some(path);
            picker.preview = RowPreview::new(editor);
        }
        picker
    }

    /// Lists every row, and previews the selected row from now on as the
    /// selection moves.
    fn start(&mut self, cx: &mut Context<Picker<Self>>) {
        // `Picker::select` is the only way the selection moves, and it
        // notifies; the delegate has no hook for it.
        self._follows = Some(cx.observe_self(|picker, cx| {
            let selected = picker.selected();
            picker.delegate.preview(selected, cx);
        }));
        self.refilter(cx);
        // The first row of the list that just opened isn't one moved to.
        let first = self.rows.get(0);
        let here = first.filter(|row| self.previews(row));
        self.preview
            .opened_at(here.map(|row| row.bookmark.line - 1));
    }

    /// Whether `row` is in the previewed editor's file.
    fn previews(&self, row: &Row) -> bool {
        Some(&row.bookmark.path) == self.previewed_path.as_ref()
    }

    /// Previews match `ix`, if it's in the previewed editor's file.
    fn preview(&mut self, ix: usize, cx: &mut App) {
        let Some(row) = self.rows.get(ix) else {
            return;
        };
        if !self.previews(row) {
            return;
        }
        let line = row.bookmark.line - 1;
        self.preview.show(line, cx);
    }

    fn refilter(&mut self, cx: &mut Context<Picker<Self>>) {
        self.rows.refilter(&self.query, |row| &row.matched);
        Picker::defer_matches_updated(cx, true);
    }
}

#[cfg(test)]
impl BookmarksPicker {
    /// The matches: each label, `path:line` and whether its file is gone.
    pub(crate) fn labels(&self) -> Vec<(String, String, bool)> {
        (self.rows.matches().iter())
            .map(|(row, _)| {
                let row = &self.rows.rows()[*row];
                (row.label.clone(), row.at.clone(), row.bookmark.missing)
            })
            .collect()
    }
}

impl PickerDelegate for BookmarksPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.query = query;
        self.refilter(cx);
    }

    fn match_count(&self) -> usize {
        self.rows.matches().len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        self.rows.row(ix).bookmark.id.to_string().into()
    }

    fn rows_fill_width(&self) -> bool {
        true
    }

    /// The name, else the line's text, its matched chars highlighted, then
    /// `path:line`, dimmed; all dimmed if the file is gone.
    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let (row, matched) = &self.rows.matches()[ix];
        let row = &self.rows.rows()[*row];
        // The chars matched in the label: those before the path.
        let length = row.label.chars().count();
        let in_label: Vec<usize> = (matched.iter().copied())
            .filter(|&ix| ix < length)
            .collect();
        let label =
            HighlightedLabel::new(row.label.clone(), char_ranges(&row.label, &in_label), &ui);
        let missing = row.bookmark.missing;
        let deleted = missing.then(|| {
            let label = tr!("workbench-bookmarks-view-deleted");
            div().flex_none().text_color(ui.muted_text).child(label)
        });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .when(missing, |row| row.opacity(0.55))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(label),
            )
            .child(
                div()
                    .ml_auto()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(ui.muted_text)
                    .child(row.at.clone()),
            )
            .children(deleted)
            .into_any_element()
    }

    /// The label and where it is, as the row shows them, and deleted if
    /// its file is gone.
    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let row = self.rows.row(ix);
        let mut parts = vec![row.label.clone(), row.at.clone()];
        if row.bookmark.missing {
            parts.push(tr!("workbench-bookmarks-view-deleted").to_string());
        }
        let parts: Vec<String> = (parts.into_iter())
            .filter(|part| !part.is_empty())
            .collect();
        parts.join(", ").into()
    }

    /// Opens the row's file at its line; a file gone from the disk is said,
    /// its row dimmed, and the picker stays.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let Some(&(row, _)) = self.rows.matches().get(ix) else {
            return false;
        };
        let Some(workbench) = self.workbench.upgrade() else {
            return true;
        };
        let row = &self.rows.rows()[row];
        if !row.path.exists() {
            let file = row.bookmark.path.display().to_string();
            let notice = Toast::info(tr!("workbench-bookmarks-picker-gone", file = file));
            let toasts = workbench.read(cx).toasts.clone();
            toasts.update(cx, |layer, cx| layer.push(notice, cx));
            let path = row.bookmark.path.clone();
            let mut rows = self.rows.rows().clone();
            for row in &mut rows {
                row.bookmark.missing |= row.bookmark.path == path;
            }
            // The same matches, the selection kept.
            self.rows.set_rows(rows);
            self.rows.refilter(&self.query, |row| &row.matched);
            cx.notify();
            return false;
        }
        let (path, line) = (row.path.clone(), row.bookmark.line);
        match self.previews(row) {
            true => {
                if let Some(editor) = self.preview.editor() {
                    editor.update(cx, |editor, _| self.preview.close_folds(editor));
                }
                self.preview.keep();
            }
            // Another file: what the previews moved in this one goes back.
            false => self.preview.restore(cx),
        }
        self.previous_focus = None;
        // Opening at a line is a jump, recorded there.
        workbench.update(cx, |workbench, cx| {
            (workbench.open_document_at(path, Some(line), None, window, cx)).detach();
        });
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.preview.restore(cx);
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn status(&self) -> Option<SharedString> {
        if self.no_root {
            Some(tr!("workbench-bookmarks-view-no-root"))
        } else if self.rows.rows().is_empty() {
            Some(tr!("workbench-bookmarks-view-none"))
        } else if self.rows.matches().is_empty() {
            Some(tr!("workbench-bookmarks-view-no-matches"))
        } else {
            None
        }
    }
}

impl Workbench {
    /// Go to Bookmark…'s picker, while it shows.
    #[cfg(test)]
    pub(crate) fn bookmarks_picker(&self, cx: &App) -> Option<Entity<Picker<BookmarksPicker>>> {
        self.shown_palette(Palette::Bookmarks, cx)
    }

    /// `bookmarks.list`: shows Go to Bookmark…'s picker, focused, in place
    /// of any other palette, or afresh if it shows.
    pub(crate) fn show_bookmarks_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_palette(window, cx);
        let previous = window.focused(cx);
        let delegate = BookmarksPicker::new(self, previous, cx);
        let placeholder = text!("workbench-bookmarks-picker-placeholder");
        let picker = cx.new(|cx| Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx));
        picker.update(cx, |picker, cx| {
            picker.delegate.start(cx);
            picker.show(window, cx);
        });
        self.show_palette(Palette::Bookmarks, picker, window, cx);
    }
}
