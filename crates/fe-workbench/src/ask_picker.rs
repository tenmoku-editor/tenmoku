//! Search: Ask the Codebase… (`search.ask_codebase`): a [`Picker`] that
//! ranks the project's code chunks ([`CodeSearch`]) for the question typed,
//! each row two lines: the chunk's icon, name, container and `path:row`,
//! then a preview line under it.
//!
//! Opening it starts the index. Queries run as the symbol picker's do: one
//! at a time, the latest typed waiting in its place, and an answer for text
//! the input no longer holds dropped. While the index builds, the status
//! line says how many files it has, and answers come from those; once the
//! index has reached its limit it says so.
//!
//! A row's preview is its doc comment's first line, the comment token
//! stripped, or else its first line of code ([`preview_line`]). Previews are
//! read ([`CodeSearch::preview`]) for the rows in view only, once the hits
//! land and as the selection moves past them; a row shows an empty second
//! line until its preview arrives.
//!
//! Moving the selection onto a row in the active editor's file previews it
//! there ([`RowPreview`]); one in another file previews nothing, as
//! previewing it would open that file. Dismissing puts the scroll and the
//! folds back. Enter opens the file at the chunk's first row, then puts the
//! caret on its name if it has one ([`name_offset`]): a jump that back
//! returns from.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use async_channel::Receiver;
use fe_gpui::EditorView;
use fe_nav::ChunkKind;
use fe_ui::{HighlightedLabel, Icon};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, Subscription, Task,
    WeakEntity, Window, div, px, svg,
};
use kiln_l10n::{text, tr};
use kiln_shell::picker::{VISIBLE_ROWS, joined_label};

use crate::{
    Workbench,
    code_search::{CodeSearch, CodeSearchHit, CodeSearchOptions},
    outline_panel::{symbol_icon, symbol_tint},
    picker::{Picker, PickerDelegate},
    workbench::{Palette, buffer_lines_picker::RowPreview},
};

/// The non-blank lines of a chunk read for its preview: enough to get past
/// a doc comment's opening line, or a section's heading.
const PREVIEW_LINES: usize = 3;

/// A chunk found, and its preview once read.
struct Row {
    hit: CodeSearchHit,
    /// What the first line shows: the name, or the file's for a header.
    name: String,
    /// `path:row`, the row 1-based.
    place: String,
    /// `None` until it's been asked for; empty until it arrives.
    preview: Option<String>,
}

impl Row {
    fn new(hit: CodeSearchHit) -> Self {
        let name = (hit.name.clone())
            .or_else(|| (hit.rel.file_name()).map(|name| name.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let place = format!("{}:{}", hit.rel.display(), hit.rows.start + 1);
        Self {
            hit,
            name,
            place,
            preview: None,
        }
    }
}

pub(crate) struct AskPicker {
    workbench: WeakEntity<Workbench>,
    /// The root it searches, as it opened; `None` with no folder open.
    root: Option<PathBuf>,
    /// Closed once the index exists.
    ready: Option<Receiver<()>>,
    /// Files indexed so far, while the index builds.
    indexing: Option<usize>,
    /// The index reached its limit, with this many files, as of the last
    /// answer.
    capped: Option<usize>,
    /// The input's text, as last given to `update_matches`.
    query: String,
    /// What `rows` are for.
    shown: Option<String>,
    rows: Vec<Row>,
    /// Bumped as `rows` are replaced, so previews read for the old ones
    /// never land on the new.
    generation: u64,
    /// Previews being read.
    reading: Vec<Task<()>>,
    /// The query to run once the running one is done.
    pending: Option<String>,
    querying: Option<Task<()>>,
    /// The running query's.
    cancel: Arc<AtomicBool>,
    preview: RowPreview,
    /// The active editor's file as it opened, the one previews show in.
    previewed_path: Option<PathBuf>,
    /// Focused before it opened, and again once it's dismissed.
    previous_focus: Option<FocusHandle>,
    _follows: Option<Subscription>,
}

impl AskPicker {
    fn new(
        workbench: WeakEntity<Workbench>,
        root: Option<PathBuf>,
        editor: Option<&Entity<EditorView>>,
        previous_focus: Option<FocusHandle>,
        cx: &App,
    ) -> Self {
        let previewed_path =
            editor.and_then(|editor| editor.read(cx).model().path().map(Path::to_owned));
        Self {
            workbench,
            root,
            ready: None,
            indexing: None,
            capped: None,
            query: String::new(),
            shown: None,
            rows: Vec::new(),
            generation: 0,
            reading: Vec::new(),
            pending: None,
            querying: None,
            cancel: Arc::default(),
            preview: RowPreview::new(editor.map(Entity::downgrade)),
            previewed_path,
            previous_focus,
            _follows: None,
        }
    }

    /// The picker is opening: `ready` is [`CodeSearch::start`]'s and
    /// `progress` the index's so far. Previews the selected row from now on
    /// as the selection moves.
    fn opened(
        &mut self,
        ready: Option<Receiver<()>>,
        progress: Option<(usize, bool)>,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.ready = ready;
        self.indexing = match progress {
            Some((_, true)) => None,
            Some((indexed, false)) => Some(indexed),
            None => Some(0),
        };
        // `Picker::select` is the only way the selection moves, and it
        // notifies; the delegate has no hook for it.
        self._follows = Some(cx.observe_self(|picker, cx| {
            let selected = picker.selected();
            picker.delegate.selected(selected, cx);
        }));
    }

    /// The index has `indexed` files while it builds, or `None` once it's
    /// built or a watcher batch applied: matches the input's text again.
    fn progressed(&mut self, indexed: Option<usize>, cx: &mut Context<Picker<Self>>) {
        self.indexing = indexed;
        if !self.query.is_empty() {
            self.update_matches(self.query.clone(), cx);
        }
        cx.notify();
    }

    /// Runs the waiting query in the background, once the index exists.
    fn run_query(&mut self, cx: &mut Context<Picker<Self>>) {
        let (Some(query), Some(ready)) = (self.pending.take(), self.ready.clone()) else {
            return;
        };
        let root = self.root.clone();
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        self.querying = Some(cx.spawn(async move |picker, cx| {
            ready.recv().await.ok();
            let search = picker.update(cx, |picker, cx| {
                let workbench = picker.delegate.workbench.upgrade()?;
                let workbench = workbench.read(cx);
                // A new root's index would answer with its own paths.
                (workbench.root() == root.as_deref()).then(|| {
                    let options = CodeSearchOptions::default();
                    (workbench.code_search).search(query.clone(), options, cancel, cx)
                })
            });
            let Ok(search) = search else { return };
            let answer = match search {
                Some(search) => Some(search.await),
                None => None,
            };
            picker
                .update(cx, |picker, cx| {
                    let this = &mut picker.delegate;
                    this.querying = None;
                    if let Some(answer) = answer
                        && this.query == query
                    {
                        let new_query = this.shown.as_ref() != Some(&query);
                        this.shown = Some(query);
                        this.capped = answer.capped.then_some(answer.indexed);
                        this.indexing = (!answer.complete).then_some(answer.indexed);
                        this.set_rows(answer.hits);
                        picker.matches_updated(new_query, cx);
                        let selected = picker.selected();
                        picker.delegate.read_previews(selected, cx);
                    }
                    picker.delegate.run_query(cx);
                })
                .ok();
        }));
    }

    fn set_rows(&mut self, hits: Vec<CodeSearchHit>) {
        self.generation += 1;
        self.reading.clear();
        self.rows = hits.into_iter().map(Row::new).collect();
        // The first row of a list that just landed isn't one moved to.
        let first = self.rows.first().map(|row| &row.hit);
        let here = first.filter(|hit| self.in_previewed_file(hit));
        self.preview.opened_at(here.map(|hit| hit.rows.start));
    }

    /// Whether `hit` is in the file of the editor previews show in.
    fn in_previewed_file(&self, hit: &CodeSearchHit) -> bool {
        let (Some(root), Some(previewed)) = (&self.root, &self.previewed_path) else {
            return false;
        };
        root.join(&hit.rel) == *previewed
    }

    /// The selection moved to `ix`: previews it in the active editor if it's
    /// that file's, and reads the previews of the rows now in view.
    fn selected(&mut self, ix: usize, cx: &mut Context<Picker<Self>>) {
        if let Some(row) = self.rows.get(ix)
            && self.in_previewed_file(&row.hit)
        {
            self.preview.show(row.hit.rows.start, cx);
        }
        self.read_previews(ix, cx);
    }

    /// Reads the previews not yet asked for of the rows in view with `ix`
    /// selected: the first page, or the page ending at it.
    fn read_previews(&mut self, ix: usize, cx: &mut Context<Picker<Self>>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let end = (ix + 1).max(VISIBLE_ROWS).min(self.rows.len());
        let start = end.saturating_sub(VISIBLE_ROWS);
        let wanted: Vec<usize> = (start..end)
            .filter(|&ix| self.rows[ix].preview.is_none())
            .collect();
        if wanted.is_empty() {
            return;
        }
        let hits: Vec<CodeSearchHit> = (wanted.iter())
            .map(|&ix| {
                self.rows[ix].preview = Some(String::new());
                self.rows[ix].hit.clone()
            })
            .collect();
        let read = CodeSearch::preview(&root, &hits, PREVIEW_LINES, cx);
        let generation = self.generation;
        self.reading.push(cx.spawn(async move |picker, cx| {
            let lines = read.await;
            picker
                .update(cx, |picker, cx| {
                    let this = &mut picker.delegate;
                    if this.generation != generation {
                        return;
                    }
                    for (ix, lines) in wanted.into_iter().zip(lines) {
                        let row = &mut this.rows[ix];
                        row.preview = Some(preview_line(row.hit.kind, &lines));
                    }
                    cx.notify();
                })
                .ok();
        }));
    }

    /// Row `ix`'s name, the question's words it matched highlighted.
    fn label(&self, ix: usize) -> HighlightedLabel {
        let row = &self.rows[ix];
        let highlights = word_ranges(&row.name, &row.hit.matched);
        HighlightedLabel {
            text: row.name.clone().into(),
            highlights,
        }
    }
}

#[cfg(test)]
impl AskPicker {
    /// Each row's accessible label, as a screen reader hears it.
    pub(crate) fn labels(&self, cx: &App) -> Vec<String> {
        (0..self.rows.len())
            .map(|ix| self.match_label(ix, cx).to_string())
            .collect()
    }

    pub(crate) fn status_text(&self) -> String {
        self.status().unwrap_or_default().to_string()
    }

    /// Whether a query is still being answered.
    pub(crate) fn busy(&self) -> bool {
        self.querying.is_some() || self.pending.is_some()
    }

    /// The input's text, as last given to `update_matches`.
    pub(crate) fn query(&self) -> &str {
        &self.query
    }
}

impl PickerDelegate for AskPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.query = query.clone();
        if query.trim().is_empty() {
            self.pending = None;
            self.shown = Some(query);
            self.set_rows(Vec::new());
            return cx.notify();
        }
        self.pending = Some(query);
        if self.querying.is_none() {
            self.run_query(cx);
        }
        cx.notify();
    }

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    /// The chunk's file and where it starts.
    fn match_id(&self, ix: usize) -> SharedString {
        let hit = &self.rows[ix].hit;
        format!("{}:{}", hit.rel.to_string_lossy(), hit.range.start).into()
    }

    fn rows_fill_width(&self) -> bool {
        true
    }

    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let row = &self.rows[ix];
        let (icon, tint) = match row.hit.kind {
            ChunkKind::Definition(kind) => (
                symbol_icon(kind),
                symbol_tint(kind, &fe_gpui::editor_palette(cx)),
            ),
            ChunkKind::Section => (Icon::Heading, None),
            ChunkKind::Header => (Icon::File, None),
        };
        let muted = |text: String| {
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(ui.muted_text)
                .child(text)
        };
        // Two lines in the picker's row height, as the extensions picker's.
        let first = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .text_size(px(11.))
            .line_height(px(12.))
            .child(
                svg()
                    .path(icon.path())
                    .size(px(12.))
                    .flex_none()
                    .text_color(tint.unwrap_or(ui.icon)),
            )
            .child(div().flex_none().child(self.label(ix)))
            .child(muted(row.hit.container.clone().unwrap_or_default()))
            .child(muted(row.place.clone()).ml_auto().flex_none());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(first)
            .child(
                div()
                    .text_size(px(10.))
                    .line_height(px(11.))
                    .truncate()
                    .text_color(ui.muted_text)
                    .child(row.preview.clone().unwrap_or_default()),
            )
            .into_any_element()
    }

    /// The name, where it is, what holds it and its preview.
    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let row = &self.rows[ix];
        joined_label([
            row.name.as_str(),
            row.place.as_str(),
            row.hit.container.as_deref().unwrap_or_default(),
            row.preview.as_deref().unwrap_or_default(),
        ])
    }

    /// Opens the chunk's file at its first row, then at its name. Refused
    /// while the rows are another query's than the input's.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        if self.shown.as_ref() != Some(&self.query) {
            return false;
        }
        let (Some(root), Some(row)) = (&self.root, self.rows.get(ix)) else {
            return false;
        };
        let Some(workbench) = self.workbench.upgrade() else {
            return true;
        };
        let hit = row.hit.clone();
        let path = root.join(&hit.rel);
        match self.in_previewed_file(&hit) {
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
        workbench.update(cx, |workbench, cx| {
            // Opening at a line is a jump, recorded there.
            let line = Some(hit.rows.start.saturating_add(1));
            let opened = workbench.open_document_at(path.clone(), line, None, window, cx);
            let Some(name) = hit.name.clone() else {
                return opened.detach();
            };
            cx.spawn_in(window, async move |workbench, cx| {
                opened.await;
                let moved = workbench.update(cx, |workbench, cx| {
                    let editor = workbench.active_editor(cx)?.clone();
                    editor.update(cx, |editor, cx| {
                        (editor.model().path() == Some(path.as_path())).then_some(())?;
                        let text = editor.model().text();
                        let at = name_offset(text, hit.rows.clone(), &name, hit.kind)?;
                        editor.select_and_reveal(at..at, cx);
                        Some(())
                    })
                });
                drop(moved);
            })
            .detach();
        });
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.querying = None;
        self.pending = None;
        self.preview.restore(cx);
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn status(&self) -> Option<SharedString> {
        if self.root.is_none() {
            Some(tr!("workbench-navigation-no-folder"))
        } else if self.query.trim().is_empty() {
            Some(tr!("workbench-search-ask-hint"))
        } else if let Some(indexed) = self.indexing {
            Some(tr!("workbench-navigation-indexing", count = indexed))
        } else if let Some(indexed) = self.capped {
            Some(tr!("workbench-search-ask-capped", count = indexed))
        } else if self.shown.as_ref() == Some(&self.query) && self.rows.is_empty() {
            Some(tr!("workbench-search-ask-none"))
        } else {
            None
        }
    }
}

/// The byte ranges of `text` where one of `words` is, ignoring case.
fn word_ranges(text: &str, words: &[String]) -> Vec<Range<usize>> {
    let lower = text.to_ascii_lowercase();
    let mut ranges: Vec<Range<usize>> = (words.iter())
        .filter(|word| !word.is_empty())
        .flat_map(|word| {
            let word = word.to_ascii_lowercase();
            (lower
                .match_indices(&word)
                .map(|(at, found)| at..at + found.len()))
            .collect::<Vec<_>>()
        })
        .filter(|range| text.is_char_boundary(range.start) && text.is_char_boundary(range.end))
        .collect();
    ranges.sort_by_key(|range| range.start);
    // Overlapping words are one highlight.
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// What follows a line's comment token, trimmed, if it's a comment: `//`,
/// `///`, `/*`, `*`, `#` and the like. An attribute such as `#[derive]`
/// isn't one.
fn comment_text(line: &str) -> Option<&str> {
    const TOKENS: &[&str] = &[
        "///", "//!", "//", "/**", "/*!", "/*", "\"\"\"", "'''", "--", ";;", ";",
    ];
    let line = line.trim();
    let rest = (TOKENS.iter().find_map(|token| line.strip_prefix(token))).or_else(|| {
        // `#` and `*` before a space or nothing, so `#[attr]`,
        // `#include` and `*ptr` stay code.
        ["#", "*"].into_iter().find_map(|token| {
            let rest = line.strip_prefix(token)?;
            (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(rest)
        })
    })?;
    let rest = rest.trim();
    let rest = ["*/", "\"\"\"", "'''"]
        .into_iter()
        .find_map(|end| rest.strip_suffix(end))
        .unwrap_or(rest);
    Some(rest.trim())
}

/// A row's preview from its chunk's first non-blank `lines`: the doc
/// comment's first line, its token stripped, or else the first line of
/// code (a Python docstring under it preferred). A section's is the first
/// line under its heading.
fn preview_line(kind: ChunkKind, lines: &[String]) -> String {
    if kind == ChunkKind::Section {
        return lines
            .get(1)
            .map(|line| line.trim().to_owned())
            .unwrap_or_default();
    }
    for (ix, line) in lines.iter().enumerate() {
        match comment_text(line) {
            Some("") => continue,
            Some(text) => return text.to_owned(),
            None => {
                let docstring = (lines.get(ix + 1))
                    .filter(|next| {
                        let next = next.trim_start();
                        next.starts_with("\"\"\"") || next.starts_with("'''")
                    })
                    .and_then(|next| comment_text(next))
                    .filter(|text| !text.is_empty());
                return docstring.unwrap_or(line.trim()).to_owned();
            }
        }
    }
    String::new()
}

/// Where `name` starts in `rows` of `text`, as a word: in the first row
/// that isn't a comment and has it, for a definition, whose doc comment
/// comes first and may name it.
fn name_offset(
    text: &fe_text::Text,
    rows: Range<u32>,
    name: &str,
    kind: ChunkKind,
) -> Option<usize> {
    let skip_comments = matches!(kind, ChunkKind::Definition(_));
    (rows.start..rows.end.min(text.row_count())).find_map(|row| {
        let line = text.row_to_string(row);
        if skip_comments && comment_text(&line).is_some() {
            return None;
        }
        let at = word_at(&line, name)?;
        Some(text.row_start(row) + at)
    })
}

/// Where `word` first stands alone in `line`, not inside a longer name.
fn word_at(line: &str, word: &str) -> Option<usize> {
    let part = |ch: char| ch.is_alphanumeric() || ch == '_';
    line.match_indices(word).map(|(at, _)| at).find(|&at| {
        let before = line[..at].chars().next_back();
        let after = line[at + word.len()..].chars().next();
        !before.is_some_and(part) && !after.is_some_and(part)
    })
}

/// Tells an open Ask picker the index's progress: [`LiveIndex`]'s
/// `on_progress` for [`CodeSearch`].
///
/// [`LiveIndex`]: crate::live_index::LiveIndex
pub(crate) fn index_progressed(
    workbench: &mut Workbench,
    indexed: Option<usize>,
    cx: &mut Context<Workbench>,
) {
    if let Some(picker) = workbench.ask_picker(cx) {
        picker.update(cx, |picker, cx| picker.delegate.progressed(indexed, cx));
    }
}

impl Workbench {
    /// The Ask picker, while it shows.
    pub(crate) fn ask_picker(&self, cx: &App) -> Option<Entity<Picker<AskPicker>>> {
        self.shown_palette(Palette::Ask, cx)
    }

    /// Shows the Ask picker, focused, in place of any other palette, or
    /// afresh if it shows, with `question` in its input, and starts the
    /// index. Nothing in a remote window: the index reads this machine's
    /// disk.
    pub(crate) fn show_ask(&mut self, question: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_remote(cx) {
            return;
        }
        self.dismiss_palette(window, cx);
        // Quick open handing over has nothing to go back to if nothing was
        // focused before it: its input is hidden now.
        let handing_over = self.quick_open().focus_handle(cx);
        let previous = window
            .focused(cx)
            .filter(|focused| *focused != handing_over);
        let editor = self.active_editor(cx).cloned();
        let root = self.root().map(Path::to_owned);
        let ready = self.code_search.start(cx);
        let progress = self.code_search.live.progress();
        let delegate = AskPicker::new(cx.entity().downgrade(), root, editor.as_ref(), previous, cx);
        let placeholder = text!("workbench-search-ask-placeholder");
        let picker = cx.new(|cx| Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx));
        picker.update(cx, |picker, cx| {
            picker.delegate.opened(ready, progress, cx);
            picker.show(window, cx);
            if !question.is_empty() {
                // Setting the text doesn't say it changed.
                let input = picker.input().clone();
                input.update(cx, |input, cx| input.set_text(question, cx));
                picker.delegate.update_matches(question.to_owned(), cx);
            }
        });
        self.show_palette(Palette::Ask, picker, window, cx);
    }
}
