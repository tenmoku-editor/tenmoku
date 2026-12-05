//! The Search panel's structural mode (structural search SS8): the
//! Structural toggle (`search.toggle_structural`, the braces beside Regex,
//! Match Case and Whole Word) takes the query as an ast-grep-style pattern
//! of fe-structural's, in one language, and lists where it matches.
//!
//! - **Exclusive** with Regex and Whole Word: turning Structural on turns
//!   them off, and turning it off turns them back as they were; turning
//!   either on turns Structural off, leaving it on.
//! - **The pattern is code**: an editor takes the query field's place,
//!   highlighted in the pattern's language, with as many lines as the
//!   pattern needs (Enter, or Shift-Enter, adds one) and its `where`
//!   section. It starts with the query's text and hands its text back to
//!   the query when Structural goes off, which searches it as text again.
//! - **The language chip**, after the toggles, names the pattern's language
//!   and opens a menu of every language there is
//!   ([`fe_syntax::language_names`], by label). Until one is picked there,
//!   turning Structural on takes the active editor's language, else Rust.
//! - **Runs as it's typed**: each edit stops the running scan at once (its
//!   batches are dropped as another generation's, as a rerun's are) and the
//!   pattern runs [`DEBOUNCE`] after the last edit. A pattern that doesn't
//!   compile clears the results and says why under the field.
//! - **The results** are [`fe_structural::scan`]'s, over the panel's root
//!   with the include and exclude globs, streamed into the panel's grouped
//!   rows: each row is a match rather than a line, showing the line it
//!   starts on with its first line highlighted, then `+N lines` for a match
//!   that runs on past it. A local window's dirty open buffer of the
//!   pattern's language under the root is matched from its text in memory
//!   ([`Pattern::find_in_text_with`]) if the scan would take its file (the
//!   globs and ignore rules), and its file is left out of the scan; the two
//!   share the match limit.
//! - **This machine's files**: fe-structural reads them, not a host's, so a
//!   remote window's structural search reads nothing and says so.
//! - **Down** on the pattern's last line moves to the results, as Down in
//!   the query does.
//! - **Replace** (SS9): the replace field is a template of fe-structural's
//!   ([`Rewrite`]). While it's shown, the scan rewrites each match too, and
//!   what that makes of it shows under its row as an added row, unless the
//!   template is empty; one whose rewrite alone would break the file's syntax
//!   is flagged there. The template's edits run the pattern again as the
//!   pattern's do; one that doesn't compile says why under the field, and
//!   nothing can be replaced with it. Dismissed files stay out of the runs a
//!   template's edits make. Replace All, a folder's or file's Replace and a
//!   match row's go through [`search_replace`] with a
//!   [`StructuralReplacer`], once the results of the pattern and the template
//!   as they are are in: it parses and matches each file's text as it is
//!   then, and leaves flagged matches out, which the outcome names. A match
//!   row's Replace takes the match at the row's line and column if its whole
//!   text is still the row's ([`match_identity`], taken by the scan from the
//!   file as it scanned it); else the file is skipped.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, commands::RunCommand};
use fe_host::{FsHost, OpenRead, SearchFailed};
use fe_project::{
    FileMatches, GlobError, LineMatch, PathFilter, SearchSummary, WalkControl, relative_path,
    walk_files,
};
use fe_structural::{
    CHECK_LIMIT, Edit, EditsError, FileResult, Match, MatchOptions, Pattern, PatternError,
    PatternErrorKind, Rewrite, RewriteError, RewriteErrorKind, ScanOptions, first_line,
    match_identity,
};
use fe_text::Text;
use fe_ui::{
    ActiveTheme as _, MenuEntry, MenuInput, PopupMenu, Role, ToggleButton, UI_SMALL, UiTheme,
    radius,
};
use gpui::{
    Anchor, AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, anchored, deferred, div, point, prelude::FluentBuilder as _, px,
};
use kiln_l10n::tr;

#[cfg(doc)]
use super::search_replace;
use super::{
    Boundary, Checked, LINE_NUMBER_WIDTH, MakeEdits, Replacement, ResultRow, RunCancel,
    SearchPanel, Status, Target, bad_glob, drop_bom, field, no_press, read_line, verbatim_label,
};
use crate::{Workbench, status_bar::language_label};

/// How long after the last edit of the pattern it runs.
pub(crate) const DEBOUNCE: Duration = Duration::from_millis(150);

/// The pattern's language when no editor is active to take it from.
pub(crate) const DEFAULT_LANGUAGE: &str = "rust";

/// The editor's command Down runs, which on the pattern's last line moves
/// to the results instead ([`SearchPanel::on_pattern_command`]).
const MOVE_DOWN: &str = "editor.move_down";

/// The most lines the pattern field shows at once; past them it scrolls.
const PATTERN_ROWS: u32 = 6;

/// The most bytes of a line a match row's preview holds, as a text search's
/// does, and how many of them come before the match in a longer line.
const PREVIEW_BYTES: usize = 512;
const PREVIEW_LEAD: usize = 64;

/// Where the language chip is among the field's options, after the four
/// toggles: its bounds are the panel's toggles' scroll handle's item.
const CHIP_ITEM: usize = 4;

/// The language menu's key context while it has focus.
const LANGUAGE_MENU: &str = "search_language_menu";

/// Structural search's part of the panel's state.
#[derive(Default)]
pub(crate) struct StructuralState {
    /// Whether the query is a structural pattern.
    pub(crate) enabled: bool,
    /// The pattern's language, by name; [`DEFAULT_LANGUAGE`] until set.
    language: Option<&'static str>,
    /// The language was picked from the chip's menu: turning Structural on
    /// again keeps it rather than taking the active editor's.
    picked: bool,
    /// The pattern as last run, compiled, or why it didn't compile.
    compiled: Option<Result<Pattern, PatternError>>,
    /// Its text, if it compiled: what the results are of.
    ran: Option<String>,
    /// The replace field's text as last seen.
    template: String,
    /// The template the results' rewrites are of, if they have any.
    previewed: Option<String>,
    /// The files dismissed from the results, which a run of the same pattern
    /// for another template leaves out too.
    dismissed: HashSet<PathBuf>,
    /// Those the run about to start is to leave out.
    carried: HashSet<PathBuf>,
    /// Told once the run's results are all in, unless another starts first.
    finished: Option<async_channel::Sender<()>>,
    /// What's shown under the replace field for a template that didn't
    /// compile.
    rewrite_error: Option<SharedString>,
    /// What's shown under the field for a pattern that didn't compile.
    error: Option<SharedString>,
    /// The pattern field, made the first time Structural turns on.
    editor: Option<Entity<EditorView>>,
    /// The pattern's text as last seen, so a redraw of the field that
    /// changes nothing doesn't search again.
    seen: String,
    /// Regex and Whole Word as they were when Structural turned on.
    saved: Option<(bool, bool)>,
    /// The run waiting out [`DEBOUNCE`] after an edit.
    debounce: Option<Task<()>>,
    /// For each file of the results, by the byte its row's match starts at
    /// in the file: what the row is of it.
    matches: HashMap<PathBuf, HashMap<u64, RowMatch>>,
    /// The open language menu, and the language of each of its entries.
    menu: Option<(PopupMenu, Vec<&'static str>)>,
    _edited: Option<Subscription>,
}

impl StructuralState {
    /// The pattern's language.
    pub(crate) fn language(&self) -> &'static str {
        self.language.unwrap_or(DEFAULT_LANGUAGE)
    }

    /// A run started: its rows are new.
    pub(super) fn restarted(&mut self) {
        self.matches.clear();
        self.dismissed.clear();
        self.finished = None;
        self.previewed = None;
        self.ran = None;
    }

    /// What `line`'s row, of the file at `path`, is of its match.
    fn row_match(&self, path: &Path, line: &LineMatch) -> Option<&RowMatch> {
        self.matches.get(path)?.get(&match_start(line))
    }

    /// Whether `line`'s row, of the file at `path`, has its rewrite's after
    /// it: an empty template's rewrites show nothing, but for being flagged.
    pub(super) fn shows_rewrite(&self, path: &Path, line: &LineMatch) -> bool {
        let empty = self.previewed.as_ref().is_some_and(String::is_empty);
        (self.row_match(path, line))
            .and_then(|row| row.rewrite.as_ref())
            .is_some_and(|rewrite| rewrite.flagged || !empty)
    }
}

/// What a match row keeps of its match beside its line.
struct RowMatch {
    /// How many lines the match runs on past its first.
    more: usize,
    /// What tells it from another at its place: `None` for a row that can't
    /// be replaced alone.
    identity: Option<u64>,
    /// What it's rewritten to, with a template.
    rewrite: Option<RowRewrite>,
}

/// A match rewritten, as a row shows it.
pub(crate) struct RowRewrite {
    /// The first line of it, cut as a match's is.
    first_line: String,
    /// How many lines it runs on past that.
    more: usize,
    /// It alone would break the file's syntax, so replacing skips it.
    flagged: bool,
}

impl RowRewrite {
    fn of(text: &str, flagged: bool) -> Self {
        RowRewrite {
            first_line: first_line(text).to_owned(),
            more: lines_past_first(text),
            flagged,
        }
    }
}

/// Every language there is, by name, with its label, by label A–Z: the
/// language menu's entries.
pub(crate) fn languages() -> Vec<(&'static str, SharedString)> {
    let mut languages: Vec<_> = fe_syntax::language_names()
        .map(|name| (name, language_label(name)))
        .collect();
    languages.sort_by_key(|(_, label)| label.to_lowercase());
    languages
}

impl SearchPanel {
    /// Whether there's a query to run: the pattern, with Structural on.
    pub(super) fn has_query(&self, cx: &App) -> bool {
        if self.structural.enabled {
            !self.pattern_text(cx).trim().is_empty()
        } else {
            !self.input.read(cx).text().is_empty()
        }
    }

    /// The pattern field's text, empty before there is one.
    pub(crate) fn pattern_text(&self, cx: &App) -> String {
        (self.structural.editor.as_ref())
            .map(|editor| editor.read(cx).model().text().to_string())
            .unwrap_or_default()
    }

    /// The pattern field, once Structural has been on: an editor whose text
    /// is the pattern.
    pub fn structural_pattern(&self) -> Option<&Entity<EditorView>> {
        self.structural.editor.as_ref()
    }

    /// Whether the replace field, and the rows' Replace buttons, show.
    pub(super) fn replace_offered(&self) -> bool {
        self.replace_shown
    }

    /// The query's field: the pattern's with Structural on.
    pub(super) fn field_focus(&self, cx: &App) -> FocusHandle {
        match &self.structural.editor {
            Some(editor) if self.structural.enabled => editor.focus_handle(cx),
            _ => self.input.focus_handle(cx),
        }
    }

    /// Whether focus is on the query's field that isn't shown: the text
    /// query's with Structural on, or the pattern's with it off.
    pub(super) fn field_swapped_out(&self, window: &Window, cx: &App) -> bool {
        if self.structural.enabled {
            self.input.focus_handle(cx).is_focused(window)
        } else {
            (self.structural.editor.as_ref())
                .is_some_and(|editor| editor.focus_handle(cx).is_focused(window))
        }
    }

    /// Down on the pattern's last line moves to the results, as Down in the
    /// text query does ([`SearchPanel::on_query_key`]). The pattern's editor
    /// binds Down to `editor.move_down`, and a binding runs before a key's
    /// listeners, so its command is taken here, on its way to the editor.
    pub(super) fn on_pattern_command(
        &mut self,
        run: &RunCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let down = run.0.command.as_str() == MOVE_DOWN && self.structural.enabled;
        if down && !self.rows.is_empty() && self.down_leaves_field(cx) {
            self.focus_results(window, cx);
            cx.stop_propagation();
        }
    }

    /// Whether Down in the query's field moves to the results: always in
    /// the text query's, which has one line, and in the pattern's only with
    /// each caret on its last display row, so that Down moves down the
    /// pattern's rows, a soft-wrapped line's included, as in any editor.
    pub(super) fn down_leaves_field(&self, cx: &App) -> bool {
        let Some(editor) = (self.structural.editor.as_ref()).filter(|_| self.structural.enabled)
        else {
            return true;
        };
        let model = editor.read(cx).model();
        let display = model.display();
        let last = display.row_count().saturating_sub(1);
        (model.selections().iter())
            .all(|selection| display.row_for_offset(selection.head()) == last)
    }

    /// Empties the pattern field, as Clear Search Results does.
    pub(super) fn clear_pattern(&mut self, cx: &mut Context<Self>) {
        self.structural.seen.clear();
        self.structural.error = None;
        self.structural.rewrite_error = None;
        self.structural.compiled = None;
        self.structural.debounce = None;
        if let Some(editor) = &self.structural.editor {
            editor.update(cx, |view, cx| replace_text(view, "", cx));
        }
    }

    /// Turns Structural on, the query's text the pattern, or off, the
    /// pattern the query again, and runs the query as it is then.
    pub fn set_structural(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.structural.enabled == on {
            return;
        }
        if on {
            self.structural.saved = Some((self.regex, self.whole_word));
            (self.regex, self.whole_word) = (false, false);
            if !self.structural.picked {
                self.structural.language = Some(self.active_language(cx));
            }
            let text = self.input.read(cx).text().to_owned();
            let language = self.structural.language();
            let editor = self.pattern_editor(cx);
            editor.update(cx, |view, cx| {
                replace_text(view, &text, cx);
                view.set_language(Some(language), cx);
            });
            self.structural.seen = text;
            self.structural.enabled = true;
        } else {
            if let Some((regex, whole_word)) = self.structural.saved.take() {
                (self.regex, self.whole_word) = (regex, whole_word);
            }
            self.leave_structural(cx);
        }
        if self.has_query(cx) {
            self.run(cx);
        } else {
            self.restart(cx);
            self.status = Status::Idle;
        }
        cx.notify();
    }

    /// Turns Structural off, its pattern the query again, leaving Regex and
    /// Whole Word as they are: one of them is turning on.
    pub(super) fn leave_structural(&mut self, cx: &mut Context<Self>) {
        let text = self.pattern_text(cx);
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        let state = &mut self.structural;
        state.enabled = false;
        state.saved = None;
        state.debounce = None;
        state.error = None;
        state.rewrite_error = None;
        state.compiled = None;
        state.menu = None;
        cx.notify();
    }

    /// Picks `language` for the pattern, as the chip's menu does, and runs
    /// it again.
    pub(crate) fn set_structural_language(
        &mut self,
        language: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.structural.language = Some(language);
        self.structural.picked = true;
        if let Some(editor) = &self.structural.editor {
            editor.update(cx, |view, cx| view.set_language(Some(language), cx));
        }
        if self.structural.enabled && self.has_query(cx) {
            self.run(cx);
        }
        cx.notify();
    }

    /// The active editor's language, if it's one there is, else
    /// [`DEFAULT_LANGUAGE`].
    fn active_language(&self, cx: &App) -> &'static str {
        let pane = self.pane.upgrade();
        let editor = pane.as_ref().and_then(|pane| pane.read(cx).active_editor());
        let name = editor.and_then(|editor| {
            let view = editor.read(cx);
            (view.syntax().map(|syntax| syntax.language().name())).or_else(|| {
                view.language_path()
                    .and_then(fe_syntax::language_name_for_path)
            })
        });
        name.and_then(|name| fe_syntax::language_names().find(|&known| known == name))
            .unwrap_or(DEFAULT_LANGUAGE)
    }

    /// The pattern field, made the first time: an editor over a path-less
    /// buffer, with no gutter and vim off, which runs the pattern as it's
    /// edited.
    fn pattern_editor(&mut self, cx: &mut Context<Self>) -> Entity<EditorView> {
        if let Some(editor) = &self.structural.editor {
            return editor.clone();
        }
        let palette = fe_gpui::editor_palette(cx);
        let theme = EditorTheme::from_palette(&palette, &EditorSettings::default(), cx);
        let editor = cx.new(|cx| {
            let mut model = EditorModel::new(Buffer::new(""), None);
            model.set_soft_wrap(true);
            let mut view = EditorView::new(model, theme, cx);
            view.set_gutter(false, cx);
            view.set_vim_off(true, cx);
            view
        });
        self.structural._edited =
            Some(cx.observe(&editor, |panel, _, cx| panel.pattern_edited(cx)));
        self.structural.editor = Some(editor.clone());
        editor
    }

    /// The pattern field changed, or only redrew: if its text is new, the
    /// running scan stops now, and the pattern runs after [`DEBOUNCE`].
    fn pattern_edited(&mut self, cx: &mut Context<Self>) {
        if !self.structural.enabled {
            return;
        }
        let text = self.pattern_text(cx);
        if text == self.structural.seen {
            return;
        }
        self.structural.seen = text;
        self.run_after_debounce(cx);
    }

    /// The replace field changed, or only redrew: if its text is new and
    /// rewrites are previewed, one that doesn't compile says so now, and the
    /// pattern runs again with it after [`DEBOUNCE`], as a pattern's edit
    /// does.
    pub(super) fn template_edited(&mut self, cx: &mut Context<Self>) {
        let text = self.replace.read(cx).text();
        if text == self.structural.template {
            return;
        }
        self.structural.template = text.to_owned();
        if self.structural.enabled && self.replace_shown && self.has_query(cx) {
            self.compile_rewrite(cx);
            self.run_after_debounce(cx);
            cx.notify();
        }
    }

    /// Stops the running scan, and runs the pattern after [`DEBOUNCE`], as
    /// [`SearchPanel::rerun_structural`] does.
    fn run_after_debounce(&mut self, cx: &mut Context<Self>) {
        // What the running scan still sends is another generation's.
        self.cancel.cancel();
        self.generation += 1;
        self.running = None;
        self.structural.debounce = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            panel
                .update(cx, |panel, cx| panel.rerun_structural(cx))
                .ok();
        }));
    }

    /// Runs the pattern, without the files dismissed from its results if
    /// it's the one they're of.
    pub(super) fn rerun_structural(&mut self, cx: &mut Context<Self>) {
        let same = (self.structural.ran.as_ref()).is_some_and(|ran| *ran == self.pattern_text(cx));
        let dismissed = std::mem::take(&mut self.structural.dismissed);
        if same {
            self.structural.carried = dismissed;
        }
        self.run(cx);
    }

    /// The files at `paths` were dismissed from the results.
    pub(super) fn dismissed(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.structural.dismissed.extend(paths);
    }

    /// The run's results are all in.
    pub(super) fn structural_finished(&mut self) {
        if let Some(finished) = self.structural.finished.take() {
            finished.try_send(()).ok();
        }
    }

    /// Runs the pattern again with the template as it is, then, once its
    /// results are in, asks whether to replace them all
    /// ([`SearchPanel::ask_replace_all`]). Nothing if it doesn't run, or
    /// another run starts first.
    pub(super) fn rerun_then_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.structural.template = self.replace.read(cx).text().to_owned();
        self.replace_shown = true;
        self.rerun_structural(cx);
        cx.notify();
        if self.running.is_none() {
            return;
        }
        let (sender, finished) = async_channel::bounded(1);
        self.structural.finished = Some(sender);
        cx.spawn_in(window, async move |panel, cx| {
            if finished.recv().await.is_ok() {
                panel
                    .update_in(cx, |panel, window, cx| {
                        panel.ask_replace_all(true, window, cx)
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// Whether Replace All has to run the pattern again first
    /// ([`SearchPanel::rerun_then_ask`]): the replace field is hidden, so
    /// nothing is rewritten with its template, or its text was set just now.
    pub(super) fn needs_rerun(&self, cx: &App) -> bool {
        let state = &self.structural;
        state.enabled
            && self.has_query(cx)
            && (!self.replace_shown || state.template != self.replace.read(cx).text())
    }

    /// The replace field's text compiled as a template for the pattern as
    /// last run, or why it can't be under the field. `None` too with no
    /// such pattern.
    fn compile_rewrite(&mut self, cx: &App) -> Option<(Pattern, Rewrite)> {
        self.structural.rewrite_error = None;
        let Some(Ok(pattern)) = &self.structural.compiled else {
            return None;
        };
        let template = self.replace.read(cx).text();
        match Rewrite::compile(pattern, template) {
            Ok(rewrite) => Some((pattern.clone(), rewrite)),
            Err(error) => {
                self.structural.rewrite_error = Some(rewrite_error_text(&error, template));
                None
            }
        }
    }

    /// Whether a replacement can be made: with Structural on, once the
    /// pattern as it is has run to its end with the template as it is, so
    /// not while a run of them waits, nor if the template doesn't compile.
    pub(super) fn can_replace(&self, cx: &App) -> bool {
        let state = &self.structural;
        !state.enabled
            || (state.debounce.is_none()
                && self.running.is_none()
                && state.previewed.as_deref() == Some(self.replace.read(cx).text())
                && matches!(self.status, Status::Done(_))
                && (state.ran.as_ref()).is_some_and(|ran| *ran == self.pattern_text(cx)))
    }

    /// The replacement of the pattern's matches with the template, or of
    /// `only` one of them: `None` unless [`SearchPanel::can_replace`] and
    /// the template compiles.
    pub(super) fn structural_replacement(
        &mut self,
        only: Option<Place>,
        cx: &mut Context<Self>,
    ) -> Option<Replacement> {
        if !self.can_replace(cx) {
            return None;
        }
        let compiled = self.compile_rewrite(cx);
        if compiled.is_none() {
            cx.notify();
        }
        let (pattern, rewrite) = compiled?;
        let replacer = StructuralReplacer::new(pattern, rewrite, only);
        Some(Replacement::Structural(Arc::new(replacer)))
    }

    /// How many of the results' matches are flagged, and how many files have
    /// no others.
    pub(super) fn flagged_counts(&self) -> (usize, usize) {
        let state = &self.structural;
        if !state.enabled {
            return (0, 0);
        }
        let flagged = |file: &FileMatches| {
            (file.lines.iter())
                .filter_map(|line| state.row_match(&file.path, line)?.rewrite.as_ref())
                .filter(|rewrite| rewrite.flagged)
                .count()
        };
        (self.files.iter()).fold((0, 0), |(matches, files), file| {
            let count = flagged(file);
            (
                matches + count,
                files + usize::from(count == file.lines.len()),
            )
        })
    }

    /// Replaces the match of row `ix` alone, if the rows are still
    /// `layout`'s, without asking. Nothing while a replacement runs.
    fn replace_match(&mut self, layout: u64, ix: usize, cx: &mut Context<Self>) {
        if layout != self.layout || self.replacing.is_some() {
            return;
        }
        let Some(&ResultRow::Line(file, line)) = self.rows.get(ix) else {
            return;
        };
        let file = &self.files[file];
        let line = &file.lines[line];
        let Some(identity) =
            (self.structural.row_match(&file.path, line)).and_then(|row| row.identity)
        else {
            return;
        };
        let only = Place {
            line: line.line_number,
            column: line.ranges.first().map_or(0, |range| range.start),
            identity,
        };
        let targets = vec![Target {
            path: file.path.clone(),
            rel: file.rel.clone(),
        }];
        let Some(replacement) = self.structural_replacement(Some(only), cx) else {
            return;
        };
        self.replace(self.boundary.clone(), targets, replacement, cx);
    }

    /// Cancels the running search and scans the root for the pattern, with
    /// the include and exclude globs; an empty pattern clears the results,
    /// and one that doesn't compile clears them and says why.
    pub(super) fn run_structural(&mut self, cx: &mut Context<Self>) {
        let generation = self.restart(cx);
        self.structural.dismissed = std::mem::take(&mut self.structural.carried);
        self.notice = None;
        self.structural.debounce = None;
        self.structural.error = None;
        self.structural.rewrite_error = None;
        let source = self.pattern_text(cx);
        self.structural.seen.clone_from(&source);
        if source.trim().is_empty() {
            self.structural.compiled = None;
            self.status = Status::Idle;
            return;
        }
        let Some(root) = self.root.clone() else {
            self.status = Status::NoFolder;
            return;
        };
        if self.in_remote_window(cx) {
            let notice = tr!("workbench-search-structural-remote").to_string();
            self.notice = Some((notice, false));
            self.status = Status::Idle;
            cx.notify();
            return;
        }
        let globs = self.globs(cx);
        if let Err(error) = filter_of(&root, &globs.0, globs.1.iter().cloned()) {
            self.status = Status::BadGlob(bad_glob(&error.glob, &error.message));
            return;
        }
        let name = self.structural.language();
        let Some(language) = fe_syntax::language_by_name(name) else {
            let label = language_label(name);
            self.structural.error = Some(tr!(
                "workbench-search-pattern-no-language",
                language = label.to_string()
            ));
            self.status = Status::Idle;
            return;
        };
        let compiled = Pattern::compile(language, &source);
        let pattern = match &compiled {
            Ok(pattern) => pattern.clone(),
            Err(error) => {
                self.structural.error = Some(pattern_error_text(error, &source, name));
                self.structural.compiled = Some(compiled);
                self.status = Status::Idle;
                cx.notify();
                return;
            }
        };
        self.structural.compiled = Some(compiled);
        self.structural.ran = Some(source);
        let rewrite = self.replace_shown.then(|| self.compile_rewrite(cx));
        let rewrite = rewrite.flatten().map(|(_, rewrite)| rewrite);
        self.structural.previewed = rewrite
            .as_ref()
            .map(|rewrite| rewrite.template().to_owned());
        self.boundary = Boundary::on(self.hosts.fs.clone(), &root).ok();
        self.status = Status::Searching;
        let dirty = self.dirty_buffers(&root, name, cx);
        let dismissed = self.structural.dismissed.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = RunCancel {
            run: cancel.clone(),
            stream: None,
        };
        let options = ScanOptions {
            threads: (self.options.threads > 0).then_some(self.options.threads),
            max_matches: self.options.max_matches,
            ..ScanOptions::default()
        };
        let fs = self.hosts.fs.clone();
        let (sender, batches) = async_channel::unbounded();
        let search = cx.background_spawn(async move {
            let summary = scan_project(
                &root,
                (&pattern, rewrite.as_ref()),
                &options,
                &globs,
                (&dirty, &dismissed),
                &*fs,
                &cancel,
                |batch| {
                    sender.send_blocking((generation, batch)).ok();
                },
            );
            Ok::<_, SearchFailed>(summary)
        });
        self.stream_results(generation, batches, search, Self::append_structural, cx);
    }

    /// Appends `generation`'s files, keeping what each row is of its match,
    /// unless it's another generation's.
    fn append_structural(
        &mut self,
        generation: u64,
        batch: Vec<ScannedFile>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        let mut files = Vec::with_capacity(batch.len());
        for ScannedFile { matched, found } in batch {
            let MatchedFile { file, more } = matched;
            if self.structural.dismissed.contains(&file.path) {
                continue;
            }
            let mut found = found.into_iter();
            let rows = self
                .structural
                .matches
                .entry(file.path.clone())
                .or_default();
            for (line, more) in file.lines.iter().zip(more) {
                let (identity, rewrite) = match found.next() {
                    Some(found) => (found.identity, found.rewrite),
                    None => (None, None),
                };
                let row = RowMatch {
                    more,
                    identity,
                    rewrite,
                };
                rows.insert(match_start(line), row);
            }
            files.push(file);
        }
        self.append(generation, files, cx);
    }

    /// Whether the panel is a remote window's. fe-structural scans this
    /// machine's files, not the host's, so structural search there finds
    /// nothing and says so ([`SearchPanel::run_structural`]).
    fn in_remote_window(&self, cx: &Context<Self>) -> bool {
        let panel = cx.entity_id();
        workbenches(cx).any(|workbench| {
            workbench.dock().read(cx).search().entity_id() == panel && workbench.is_remote(cx)
        })
    }

    /// The dirty editors' buffers of every local window under `root` of
    /// `language` by path, as the scan takes a file's language: one per
    /// file. A remote window's are another machine's files.
    fn dirty_buffers(&self, root: &Path, language: &str, cx: &App) -> Vec<Dirty> {
        let mut seen = HashSet::new();
        let local = workbenches(cx).filter(|workbench| !workbench.is_remote(cx));
        let editors = local.flat_map(|workbench| workbench.file_editors(cx));
        editors
            .filter_map(|editor| {
                let model = editor.read(cx).model();
                let path = model.path()?;
                let rel_path = path.strip_prefix(root).ok()?.to_owned();
                let ours = fe_syntax::language_name_for_path(path) == Some(language);
                (model.is_dirty() && ours && seen.insert(path.to_owned())).then(|| Dirty {
                    path: path.to_owned(),
                    rel: relative_path(root, path),
                    rel_path,
                    text: model.buffer().text().clone(),
                })
            })
            .collect()
    }

    /// The query's field, the options after its text: the text query's, or
    /// with Structural on the pattern's, the language chip after the
    /// toggles.
    pub(super) fn query_field(
        &self,
        toggles: impl IntoIterator<Item = ToggleButton>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chip = self.structural.enabled.then(|| self.language_chip(cx));
        let options = div()
            .id("search-options")
            .flex()
            .flex_none()
            .gap_0p5()
            .track_scroll(&self.toggles)
            .children(toggles)
            .children(chip)
            .into_any_element();
        match &self.structural.editor {
            Some(editor) if self.structural.enabled => pattern_field(editor, options, cx),
            _ => field("search-field", &self.input, vec![options], cx).into_any_element(),
        }
    }

    /// The chip naming the pattern's language, which opens the language
    /// menu.
    fn language_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let label = language_label(self.structural.language());
        div()
            .flex_none()
            .debug_selector(|| "search-language-chip".into())
            .child(
                ToggleButton::new(
                    "search-language",
                    label,
                    tr!("workbench-search-language"),
                    &ui,
                )
                .on(self.structural.menu.is_some())
                .on_click(
                    cx.listener(|panel, _, window, cx| panel.toggle_language_menu(window, cx)),
                ),
            )
            .into_any_element()
    }

    /// Opens the language menu under the chip, focused, the pattern's
    /// language highlighted; or closes it if it's open.
    pub(crate) fn toggle_language_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((menu, _)) = self.structural.menu.take() {
            menu.close(window, cx);
            cx.notify();
            return;
        }
        if !self.structural.enabled {
            return;
        }
        let languages = languages();
        let entries = (languages.iter())
            .map(|(_, label)| MenuEntry::Item {
                title: label.clone(),
                shortcut: None,
            })
            .collect();
        let opener = self.field_focus(cx);
        let mut menu = PopupMenu::new(entries).item_nodes().take_focus(
            &opener,
            LANGUAGE_MENU,
            window,
            cx,
            |panel: &mut SearchPanel, _, cx| {
                panel.structural.menu = None;
                cx.notify();
            },
        );
        let current = self.structural.language();
        menu.set_highlighted(languages.iter().position(|(name, _)| *name == current));
        let names = languages.into_iter().map(|(name, _)| name).collect();
        self.structural.menu = Some((menu, names));
        cx.notify();
    }

    /// What the language menu's keys and pointer ask: a language picked, or
    /// the menu closed. A press on the chip is its click's, which closes it.
    fn on_language_menu_input(
        &mut self,
        input: MenuInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on_chip = |panel: &Self, at| panel.chip_bounds().is_some_and(|chip| chip.contains(&at));
        let chosen = match input {
            MenuInput::Handled => return cx.notify(),
            MenuInput::PressedOutside(at) if on_chip(self, at) => return,
            MenuInput::Chosen(ix) => Some(ix),
            MenuInput::Escape | MenuInput::PressedOutside(_) => None,
        };
        let Some((menu, names)) = self.structural.menu.take() else {
            return;
        };
        menu.close(window, cx);
        if let Some(&language) = chosen.and_then(|ix| names.get(ix)) {
            self.set_structural_language(language, cx);
        }
        cx.notify();
    }

    /// Where the language chip was drawn last.
    fn chip_bounds(&self) -> Option<Bounds<Pixels>> {
        self.toggles.bounds_for_item(CHIP_ITEM)
    }

    /// The open language menu, drawn over the window under the chip.
    pub(super) fn language_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (menu, _) = self.structural.menu.as_ref()?;
        let wrapper = menu.render(
            "search-language-menu",
            cx,
            |panel| Some(&mut panel.structural.menu.as_mut()?.0),
            Self::on_language_menu_input,
        );
        let wrapper = fe_ui::node(
            wrapper,
            window,
            cx,
            Role::Menu,
            tr!("workbench-search-language-menu"),
        );
        let chip = self.chip_bounds().unwrap_or_default();
        Some(
            deferred(
                anchored()
                    .position(chip.bottom_left() + point(px(0.), px(2.)))
                    .anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(px(4.))
                    .child(
                        div()
                            .id("search-language-menu-scroll")
                            .max_h(px(320.))
                            .overflow_y_scroll()
                            .child(wrapper),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Why the pattern didn't compile, under the field.
    pub(super) fn pattern_error(&self, ui: &UiTheme) -> Option<AnyElement> {
        let error = (self.structural.error.clone()).filter(|_| self.structural.enabled)?;
        Some(inline_error("search-pattern-error", error, ui))
    }

    /// Why the template didn't compile, under the replace field.
    pub(super) fn rewrite_error(&self, ui: &UiTheme) -> Option<AnyElement> {
        let error = (self.structural.rewrite_error.clone())
            .filter(|_| self.structural.enabled && self.replace_offered())?;
        Some(inline_error("search-rewrite-error", error, ui))
    }

    /// `+N lines` after the `line`th row of the `file`th file, for a match
    /// that runs on past its first line.
    pub(super) fn more_lines_label(
        &self,
        file: usize,
        line: usize,
        ui: &UiTheme,
    ) -> Option<AnyElement> {
        Some(more_lines_text(self.more_lines(file, line)?, ui))
    }

    /// The Replace button of match row `ix`, while the replace field shows:
    /// it replaces that match alone. Disabled unless `can_replace`. A flagged
    /// match's isn't: its file may have changed since, so replacing it says.
    pub(super) fn replace_match_button(
        &self,
        ix: usize,
        can_replace: bool,
        ui: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.structural.enabled || !self.replace_offered() {
            return None;
        }
        let ResultRow::Line(file, line) = self.rows[ix] else {
            return None;
        };
        let file = &self.files[file];
        let row = self.structural.row_match(&file.path, &file.lines[line])?;
        row.identity?;
        let layout = self.layout;
        Some(
            div()
                .flex_none()
                .debug_selector(move || format!("search-replace-match:{ix}"))
                .when(!can_replace, no_press)
                .child(
                    ToggleButton::new(
                        ("search-replace-match", ix),
                        tr!("workbench-search-replace-in-row"),
                        tr!("workbench-search-replace-match"),
                        ui,
                    )
                    .disabled(!can_replace)
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        cx.stop_propagation();
                        panel.replace_match(layout, ix, cx)
                    })),
                )
                .into_any_element(),
        )
    }

    /// Fills `row`, the `ix`th, with what the match `at` (a file and a line
    /// of it) is rewritten to: an added line, on the diff's fill, flagged if
    /// the match is. A click on it is its match's row's.
    pub(super) fn rewrite_row(
        &self,
        row: Stateful<Div>,
        ix: usize,
        (file, line): (usize, usize),
        ui: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let layout = self.layout;
        let fill = fe_gpui::editor_palette(cx).editor.diff_added_row;
        let file = &self.files[file];
        let rewrite = (self.structural.row_match(&file.path, &file.lines[line]))
            .and_then(|row| row.rewrite.as_ref());
        let row = row
            .bg(gpui::rgba(fill.to_rgba_u32()))
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.click_line(layout, ix.saturating_sub(1), window, cx)
            }))
            .child(
                div()
                    .flex_none()
                    .min_w(LINE_NUMBER_WIDTH)
                    .text_right()
                    .text_color(ui.muted_text)
                    .child(verbatim_label("+")),
            );
        let Some(rewrite) = rewrite else {
            return row;
        };
        let more = (rewrite.more > 0).then(|| more_lines_text(rewrite.more, ui));
        let flagged = rewrite.flagged.then(|| {
            div()
                .flex_none()
                .text_color(ui.error_text)
                .text_size(UI_SMALL.size)
                .line_height(UI_SMALL.line_height)
                .debug_selector(move || format!("search-rewrite-flagged:{ix}"))
                .child(tr!("workbench-search-rewrite-flagged"))
        });
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(ui.text)
                .debug_selector(move || format!("search-rewrite-text:{ix}"))
                .child(SharedString::from(rewrite.first_line.clone())),
        )
        .children(more)
        .children(flagged)
    }

    /// How many lines the `line`th row's match of the `file`th file runs on
    /// past its first, if any.
    fn more_lines(&self, file: usize, line: usize) -> Option<usize> {
        let file = self.files.get(file)?;
        let line = file.lines.get(line)?;
        let more = self.structural.row_match(&file.path, line)?.more;
        (more > 0).then_some(more)
    }
}

/// `+N lines`, for text that runs on `lines` past its first.
fn more_lines_text(lines: usize, ui: &UiTheme) -> AnyElement {
    div()
        .flex_none()
        .text_color(ui.muted_text)
        .text_size(UI_SMALL.size)
        .line_height(UI_SMALL.line_height)
        .child(tr!("workbench-search-more-lines", lines = lines))
        .into_any_element()
}

/// The pattern field: the editor, as tall as its lines up to
/// [`PATTERN_ROWS`], then `options`, in a field's border.
fn pattern_field(editor: &Entity<EditorView>, options: AnyElement, cx: &App) -> AnyElement {
    let colors = cx.theme().colors;
    let view = editor.read(cx);
    let theme = view.theme();
    let line_height = (theme.font_size * theme.line_height).round();
    let rows = view.model().display().row_count().clamp(1, PATTERN_ROWS);
    let height = line_height * rows as f32;
    div()
        .debug_selector(|| "search-pattern-field".into())
        .flex()
        .items_start()
        .w_full()
        .rounded(radius::CONTROL)
        .border_1()
        .border_color(colors.border.control)
        .bg(colors.surface.panel)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(height)
                .my_0p5()
                .pl_1()
                .overflow_hidden()
                .child(editor.clone()),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .pr_1()
                // A toggle keeps focus where it was.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(options),
        )
        .into_any_element()
}

/// `error` under the field it's of.
fn inline_error(selector: &'static str, error: SharedString, ui: &UiTheme) -> AnyElement {
    div()
        .flex_none()
        .px_3()
        .pb_1()
        .text_color(ui.error_text)
        .debug_selector(move || selector.into())
        .child(error)
        .into_any_element()
}

/// Puts `text` in place of the editor's, the caret at its end.
fn replace_text(view: &mut EditorView, text: &str, cx: &mut Context<EditorView>) {
    let model = view.model_mut();
    model.select_all();
    model.insert(text);
    cx.notify();
}

/// What's shown under the field for `error`, compiling `source` in the
/// language called `language`: why, and where, by line and column from 1.
fn pattern_error_text(error: &PatternError, source: &str, language: &str) -> SharedString {
    let before = &source[..source.floor_char_boundary(error.offset.min(source.len()))];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |nl| nl + 1);
    let column = before[line_start..].chars().count() + 1;
    let why = match error.kind {
        PatternErrorKind::Empty => return tr!("workbench-search-pattern-empty"),
        PatternErrorKind::Syntax => tr!(
            "workbench-search-pattern-syntax",
            language = language_label(language).to_string()
        ),
        PatternErrorKind::MetavarNotANode => tr!("workbench-search-pattern-metavar-not-a-node"),
        PatternErrorKind::MixedMetavar => tr!("workbench-search-pattern-mixed-metavar"),
        PatternErrorKind::UnknownConstraint => tr!("workbench-search-pattern-unknown-constraint"),
        PatternErrorKind::UnboundMetavar => tr!("workbench-search-pattern-unbound-metavar"),
        PatternErrorKind::InvalidRegex => tr!("workbench-search-pattern-invalid-regex"),
        PatternErrorKind::VaryingRepeats => tr!("workbench-search-pattern-varying-repeats"),
        PatternErrorKind::ParseFailed => tr!(
            "workbench-search-pattern-parse-failed",
            language = language_label(language).to_string()
        ),
    };
    tr!(
        "workbench-search-pattern-error",
        reason = why.to_string(),
        line = line,
        column = column
    )
}

/// What's shown under the replace field for `error`, compiling `template`:
/// why, and where, by column from 1.
fn rewrite_error_text(error: &RewriteError, template: &str) -> SharedString {
    let before = &template[..template.floor_char_boundary(error.offset.min(template.len()))];
    let why = match error.kind {
        RewriteErrorKind::UnknownMetavar => tr!("workbench-search-rewrite-unknown-metavar"),
        RewriteErrorKind::AnonymousMetavar => tr!("workbench-search-rewrite-anonymous-metavar"),
        RewriteErrorKind::MixedMetavar => tr!("workbench-search-pattern-mixed-metavar"),
    };
    tr!(
        "workbench-search-rewrite-error",
        reason = why.to_string(),
        column = before.chars().count() + 1
    )
}

/// Where a match row's match is, to replace it alone: its line, from 1, the
/// byte in it it starts at, and its [`match_identity`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    line: u64,
    column: usize,
    identity: u64,
}

/// [`match_identity`] of `matched` in `source`.
fn identity_in(source: &str, matched: &Match) -> u64 {
    match_identity(source.get(matched.range.clone()).unwrap_or_default())
}

/// Where byte `at` of `source` is: its line, from 1, and the byte in it.
fn place_of(source: &str, at: usize) -> (u64, usize) {
    let before = &source.as_bytes()[..at];
    let line = before.iter().filter(|&&byte| byte == b'\n').count();
    let start = (before.iter().rposition(|&byte| byte == b'\n')).map_or(0, |nl| nl + 1);
    (line as u64 + 1, at - start)
}

/// A structural replacement: the pattern's matches in a text, parsed as it
/// is then, rewritten with the template, but for those whose rewrite would
/// break the text's syntax; or `only` the match at a place.
pub(crate) struct StructuralReplacer {
    pattern: Pattern,
    rewrite: Rewrite,
    only: Option<Place>,
}

impl StructuralReplacer {
    pub(super) fn new(pattern: Pattern, rewrite: Rewrite, only: Option<Place>) -> Self {
        StructuralReplacer {
            pattern,
            rewrite,
            only,
        }
    }
}

impl MakeEdits for StructuralReplacer {
    fn edits(&self, text: &str) -> super::search_replace::Edits {
        self.checked(text)
            .map_or_else(|_| Vec::new(), |checked| checked.edits)
    }

    /// Each text gets as long as a scanned file does; one that takes longer,
    /// or that doesn't hold the `only` match any more, is skipped.
    fn checked(&self, text: &str) -> Result<Checked, String> {
        let failed = || {
            let language = language_label(self.pattern.language().name()).to_string();
            tr!("workbench-search-why-not-parsed", language = language).to_string()
        };
        let changed = || tr!("workbench-search-why-match-changed").to_string();
        let deadline = Instant::now() + ScanOptions::default().file_deadline;
        let mut stop = || Instant::now() >= deadline;
        let language = self.pattern.language();
        let tree = fe_syntax::parse_str(language, text, &mut stop).ok_or_else(failed)?;
        let opts = MatchOptions::default();
        let edits = (self.pattern)
            .edits(&self.rewrite, text, &tree, &opts, &mut stop)
            .map_err(|_| failed())?;
        let mut edits = edits.edits;
        if let Some(only) = self.only {
            let found = (self.pattern)
                .find_all(text, &tree, &opts, &mut stop)
                .map_err(|_| failed())?;
            let matched = (found.iter())
                .find(|matched| {
                    place_of(text, matched.range.start) == (only.line, only.column)
                        && identity_in(text, matched) == only.identity
                })
                .ok_or_else(changed)?;
            edits.retain(|edit| edit.range == matched.range);
            // The check takes the file's edits together first, and some can
            // make up for one another: this one is made alone.
            if text.len() <= CHECK_LIMIT && !tree.root_node().has_error() {
                let alone = fe_structural::apply_edits(text, &edits);
                let after = fe_syntax::parse_str(language, &alone, &mut stop);
                let breaks = after.ok_or_else(failed)?.root_node().has_error();
                edits.iter_mut().for_each(|edit| edit.flagged |= breaks);
            }
        }
        let matched = edits.len();
        edits.retain(|edit| !edit.flagged);
        Ok(Checked {
            flagged: matched - edits.len(),
            edits: edits.into_iter().map(Edit::into_pair).collect(),
        })
    }
}

/// A file's match rows, and for each how many lines its match runs on past
/// its first.
pub(crate) struct MatchedFile {
    pub(crate) file: FileMatches,
    pub(crate) more: Vec<usize>,
}

/// A file's match rows, and what each is of its match beside.
pub(crate) struct ScannedFile {
    pub(crate) matched: MatchedFile,
    /// For each row, in order; or empty, for rows that can't be replaced
    /// alone and have no rewrites.
    pub(crate) found: Vec<Found>,
}

/// A match as its row keeps it: its [`match_identity`], if it's known, and what
/// it's rewritten to, with a template.
pub(crate) struct Found {
    identity: Option<u64>,
    rewrite: Option<RowRewrite>,
}

/// A dirty open buffer to match from memory: its file's path, that path
/// from the root as the results show it and as it is, and its text.
struct Dirty {
    path: PathBuf,
    rel: String,
    rel_path: PathBuf,
    text: Text,
}

impl Dirty {
    /// Its path from the root as a glob ([`literal_glob`]) can name it:
    /// `None` for a name that isn't UTF-8.
    fn named(&self) -> Option<&str> {
        self.rel_path.to_str().map(|_| self.rel.as_str())
    }
}

/// Where `line`'s match starts in its file: what a row's `+N lines` is kept
/// by.
fn match_start(line: &LineMatch) -> u64 {
    let start = line.ranges.first().map_or(0, |range| range.start);
    line.line_offset + start as u64
}

/// Every window's workbench.
fn workbenches(cx: &App) -> impl Iterator<Item = &Workbench> {
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.read(cx).ok())
}

/// The path filter of the `include` globs and the `exclude` ones, in order:
/// as the panel's fields make it, with globs added for [`scan_project`].
fn filter_of(
    root: &Path,
    include: &[String],
    exclude: impl IntoIterator<Item = String>,
) -> Result<PathFilter, GlobError> {
    let exclude: Vec<String> = exclude.into_iter().collect();
    let include: Vec<&str> = include.iter().map(String::as_str).collect();
    let exclude: Vec<&str> = exclude.iter().map(String::as_str).collect();
    PathFilter::new(root, &include, &exclude)
}

/// A glob matching just `rel`, `/`-separated from the root: anchored, with
/// each character a glob or an ignore line gives a meaning escaped.
fn literal_glob(rel: &str) -> String {
    let mut glob = String::with_capacity(rel.len() + 1);
    glob.push('/');
    for ch in rel.chars() {
        if matches!(
            ch,
            '\\' | '*' | '?' | '[' | ']' | '{' | '}' | '!' | '#' | ' '
        ) {
            glob.push('\\');
        }
        glob.push(ch);
    }
    glob
}

/// The `dirty` buffers whose files the scan's walk would take: with the
/// panel's `include` and `exclude` globs, the ignore rules and hidden files
/// as the walk has them, each by its path as it is. The walk is pruned to
/// them (every other path is excluded ahead of the panel's own globs, which
/// still win), so it lists only their folders: for a name that isn't UTF-8,
/// which no glob spells, everything under the last folder above it that
/// one does. A buffer whose file isn't on disk isn't taken, as
/// the scan wouldn't take it.
fn eligible<'a>(
    root: &Path,
    include: &[String],
    exclude: &[String],
    dirty: &'a [Dirty],
    cancel: &Arc<AtomicBool>,
) -> Vec<&'a Dirty> {
    if dirty.is_empty() {
        return Vec::new();
    }
    let mut only = vec!["*".to_owned()];
    let mut folders = HashSet::new();
    for buffer in dirty {
        // Each folder on the way down, while its name can be spelled in a
        // glob; past one that can't, everything under the last that can.
        let mut folder = PathBuf::new();
        let mut named = true;
        let mut names = buffer.rel_path.iter().peekable();
        while let Some(name) = names.next() {
            if names.peek().is_none() {
                break;
            }
            let next = folder.join(name);
            if next.to_str().is_none() {
                named = false;
                break;
            }
            if folders.insert(next.clone()) {
                let glob = literal_glob(&relative_path(Path::new(""), &next));
                only.push(format!("!{glob}"));
            }
            folder = next;
        }
        match buffer.named() {
            Some(rel) if named => only.push(format!("!{}", literal_glob(rel))),
            _ if folder.as_os_str().is_empty() => only.push("!/**".to_owned()),
            _ => {
                let glob = literal_glob(&relative_path(Path::new(""), &folder));
                only.push(format!("!{glob}/**"));
            }
        }
    }
    let Ok(filter) = filter_of(
        root,
        include,
        only.into_iter().chain(exclude.iter().cloned()),
    ) else {
        return Vec::new();
    };
    let wanted: HashSet<&Path> = (dirty.iter())
        .map(|buffer| buffer.rel_path.as_path())
        .collect();
    let taken = std::sync::Mutex::new(HashSet::new());
    walk_files(root, 1, &filter, cancel.clone(), |file| {
        let mut taken = taken
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if wanted.contains(file.rel.as_path()) {
            taken.insert(file.rel);
        }
        match taken.len() == wanted.len() {
            true => WalkControl::Stop,
            false => WalkControl::Continue,
        }
    });
    let taken = taken
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    (dirty.iter())
        .filter(|buffer| taken.contains(&buffer.rel_path))
        .collect()
}

/// Matches `pattern` in the `dirty` buffers' text, then scans `root` for it
/// as [`fe_structural::scan`] does but for their files, handing each batch
/// of files with matches to `send` (the dirty buffers' first, in one
/// batch). A buffer is matched only if the scan would take its file
/// ([`eligible`]), and its file is excluded from the scan, so it neither
/// shows nor counts towards [`ScanOptions::max_matches`], which the two
/// share: past it, as the scan does, the last file's matches are cut and the
/// search ends truncated. The `dismissed` files, by path, are left out of
/// both, and of the count. A dirty or dismissed file no glob can name is
/// scanned all the same and its matches dropped: the scan's own limit, which would count
/// them, is lifted then, and the room kept as they come, so `cancel` is set
/// once there's none. With a `rewrite`, each match's is worked out too.
/// Stops once `cancel` is set.
#[allow(clippy::too_many_arguments)]
fn scan_project(
    root: &Path,
    (pattern, rewrite): (&Pattern, Option<&Rewrite>),
    options: &ScanOptions,
    (include, exclude): &(Vec<String>, Vec<String>),
    (dirty, dismissed): (&[Dirty], &HashSet<PathBuf>),
    fs: &dyn FsHost,
    cancel: &Arc<AtomicBool>,
    mut send: impl FnMut(Vec<ScannedFile>),
) -> SearchSummary {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let mut summary = SearchSummary::default();
    fn count(batch: &[ScannedFile], summary: &mut SearchSummary) {
        summary.files_matched += batch.len();
        summary.matches += batch
            .iter()
            .map(|file| file.matched.file.lines.len())
            .sum::<usize>();
    }
    let mut room = options.max_matches;
    let mut memory = Vec::new();
    for buffer in eligible(root, include, exclude, dirty, cancel) {
        if cancelled() || summary.truncated {
            break;
        }
        if dismissed.contains(&buffer.path) {
            continue;
        }
        let source = buffer.text.to_string();
        let opts = MatchOptions::default();
        let Some(tree) = fe_syntax::parse_str(pattern.language(), &source, cancelled) else {
            continue;
        };
        let Ok(found) = pattern.find_all(&source, &tree, &opts, &mut || cancelled()) else {
            continue;
        };
        summary.files_searched += 1;
        if found.len() > room {
            summary.truncated = true;
        }
        let kept = &found[..found.len().min(room)];
        room -= kept.len();
        if !kept.is_empty() {
            // As long as a scanned file's: past it, they have no rewrites.
            let deadline = Instant::now() + options.file_deadline;
            let mut stop = || cancelled() || Instant::now() >= deadline;
            let edits = match rewrite {
                Some(rewrite) => pattern.edits(rewrite, &source, &tree, &opts, &mut stop),
                None => Ok(Default::default()),
            };
            memory.push(from_memory(buffer, &source, kept, edits));
        }
    }
    if !memory.is_empty() && !cancelled() {
        count(&memory, &mut summary);
        send(memory);
    }
    if summary.truncated || cancelled() {
        summary.cancelled = cancelled();
        return summary;
    }
    // The files the scan mustn't report: by path, and from the root.
    let skipped: HashMap<&Path, &Path> = (dirty.iter())
        .map(|buffer| (buffer.path.as_path(), buffer.rel_path.as_path()))
        .chain((dismissed.iter()).filter_map(|path| {
            let rel = path.strip_prefix(root).ok()?;
            Some((path.as_path(), rel))
        }))
        .collect();
    let unskipped = || filter_of(root, include, exclude.iter().cloned());
    // An empty path from the root is the root, a file: no glob names it.
    let name = |rel: &Path| {
        let named = rel.to_str().is_some() && !rel.as_os_str().is_empty();
        named.then(|| literal_glob(&relative_path(Path::new(""), rel)))
    };
    let named = skipped.values().filter_map(|rel| name(rel));
    let filter = filter_of(root, include, exclude.iter().cloned().chain(named));
    let Ok(filter) = filter.or_else(|_| unskipped()) else {
        return summary;
    };
    // A skipped file no glob names is scanned, its matches dropped as they
    // come, so they mustn't count towards the scan's own limit: the room is
    // kept here instead, and the scan stopped once it's out.
    let unnamed = skipped.values().any(|rel| name(rel).is_none());
    let options = ScanOptions {
        max_matches: if unnamed { usize::MAX } else { room },
        ..options.clone()
    };
    let mut cut = false;
    let scanned = fe_structural::scan(
        root,
        pattern,
        rewrite,
        &options,
        &filter,
        cancel.clone(),
        |files| {
            let mut kept = Vec::new();
            for mut file in files {
                if cut || skipped.contains_key(file.path.as_path()) {
                    continue;
                }
                if file.matches.len() > room {
                    file.matches.truncate(room);
                    cut = true;
                }
                room -= file.matches.len();
                if !file.matches.is_empty() {
                    kept.push(file);
                }
            }
            let batch: Vec<ScannedFile> = (kept.into_iter())
                .map(|file| from_disk(fs, file, &cancelled))
                .collect();
            if !batch.is_empty() && !cancelled() {
                count(&batch, &mut summary);
                send(batch);
            }
            if cut {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    summary.files_searched += scanned.files_parsed;
    summary.binary_skipped = scanned.non_utf8;
    summary.errors = scanned.errors;
    summary.truncated = scanned.truncated || cut;
    summary.cancelled = scanned.cancelled && !cut;
    summary
}

/// A dirty buffer's rows for `found`, its matches in its text `source`, and
/// their `edits` there.
fn from_memory(
    buffer: &Dirty,
    source: &str,
    found: &[Match],
    edits: Result<fe_structural::Edits, EditsError>,
) -> ScannedFile {
    let edits = edits.map_or_else(|_| Vec::new(), |edits| edits.edits);
    let edits: HashMap<usize, Edit> = (edits.into_iter())
        .map(|edit| (edit.range.start, edit))
        .collect();
    let rows = (found.iter())
        .map(|matched| Found {
            identity: Some(identity_in(source, matched)),
            rewrite: (edits.get(&matched.range.start))
                .map(|edit| RowRewrite::of(&edit.text, edit.flagged)),
        })
        .collect();
    let bytes = source.as_bytes();
    // Matches come in tree order, so their starts never go back: the line
    // and its start are carried forward.
    let (mut at, mut line, mut line_start) = (0, 0, 0);
    let mut lines = Vec::with_capacity(found.len());
    let mut more = Vec::with_capacity(found.len());
    for matched in found {
        let start = matched.range.start.min(bytes.len());
        if start < at {
            (at, line, line_start) = (0, 0, 0);
        }
        let skipped = &bytes[at..start];
        line += skipped.iter().filter(|&&byte| byte == b'\n').count();
        if let Some(nl) = skipped.iter().rposition(|&byte| byte == b'\n') {
            line_start = at + nl + 1;
        }
        at = start;
        let line_end = (bytes[line_start..].iter().position(|&byte| byte == b'\n'))
            .map_or(bytes.len(), |nl| line_start + nl);
        let text = source.get(matched.range.clone()).unwrap_or_default();
        let first = first_line(text);
        let row_text = source.get(line_start..line_end).unwrap_or_default();
        let row_text = row_text.strip_suffix('\r').unwrap_or(row_text);
        lines.push(match_line(
            row_text,
            line as u64 + 1,
            line_start as u64,
            start - line_start,
            first.len(),
        ));
        more.push(lines_past_first(text));
    }
    ScannedFile {
        matched: MatchedFile {
            file: FileMatches {
                path: buffer.path.clone(),
                rel: buffer.rel.clone(),
                lines,
            },
            more,
        },
        found: rows,
    }
}

/// A scanned file's rows, each match's line read again on `fs` for its
/// preview. A line that no longer holds its match, the file having changed
/// since, or that can't be read, shows the match's first line alone.
fn from_disk(fs: &dyn FsHost, file: FileResult, cancelled: &dyn Fn() -> bool) -> ScannedFile {
    let source = fs.open_read(&file.path, &OpenRead::NoFollow).ok();
    let mut lines = Vec::with_capacity(file.matches.len());
    let mut more = Vec::with_capacity(file.matches.len());
    let mut found = Vec::with_capacity(file.matches.len());
    for row in &file.matches {
        let line_offset = row.range.start.saturating_sub(row.start_col);
        let len = row.start_col + row.first_line.len() + PREVIEW_BYTES;
        let read = (source.as_deref()).and_then(|source| {
            read_line(source, line_offset as u64, len, cancelled)
                .ok()?
                .ok()
        });
        let read = read.map(|(bytes, terminated)| {
            let bom = line_offset == 0 && bytes.starts_with(b"\xEF\xBB\xBF");
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            if terminated && text.ends_with('\r') {
                text.pop();
            }
            (text, bom)
        });
        let holds = |text: &str| {
            (text.get(row.start_col..)).is_some_and(|rest| rest.starts_with(&row.first_line))
        };
        let line_number = row.start_line as u64 + 1;
        let first = row.start_col..row.start_col + row.first_line.len();
        let mut line = match &read {
            Some((text, _)) if holds(text) => match_line(
                text,
                line_number,
                line_offset as u64,
                row.start_col,
                row.first_line.len(),
            ),
            _ => LineMatch {
                line_number,
                line_offset: line_offset as u64,
                ranges: vec![first],
                preview: row.first_line.clone(),
                preview_start: row.start_col,
            },
        };
        // The editor's text has no byte order mark.
        if read.as_ref().is_some_and(|(_, bom)| *bom) {
            drop_bom(&mut line, 3);
        }
        lines.push(line);
        let past_first = row.line_count.saturating_sub(1);
        more.push(past_first);
        found.push(Found {
            identity: Some(row.identity),
            rewrite: (row.rewritten.as_ref()).map(|text| RowRewrite::of(text, row.flagged)),
        });
    }
    ScannedFile {
        matched: MatchedFile {
            file: FileMatches {
                path: file.path,
                rel: relative_path(Path::new(""), &file.rel),
                lines,
            },
            more,
        },
        found,
    }
}

/// A match's row: line `line_number` of its file, `text`, starting at byte
/// `line_offset`, the match's first line highlighted from byte `col` for
/// `len` bytes. A line over [`PREVIEW_BYTES`] shows a window of it holding
/// the match's start.
pub(crate) fn match_line(
    text: &str,
    line_number: u64,
    line_offset: u64,
    col: usize,
    len: usize,
) -> LineMatch {
    let col = text.floor_char_boundary(col.min(text.len()));
    let end = text.ceil_char_boundary((col + len).min(text.len()));
    let (preview, preview_start) = if text.len() <= PREVIEW_BYTES {
        (text.to_owned(), 0)
    } else {
        let start = text.floor_char_boundary(col.saturating_sub(PREVIEW_LEAD));
        let stop = text.floor_char_boundary((start + PREVIEW_BYTES).min(text.len()));
        (text[start..stop].to_owned(), start)
    };
    let matched = col..end;
    LineMatch {
        line_number,
        line_offset,
        ranges: vec![matched],
        preview,
        preview_start,
    }
}

/// How many lines a match's `text` runs on past its first: a line break
/// ending it doesn't start another.
fn lines_past_first(text: &str) -> usize {
    let spanned = text.strip_suffix('\n').unwrap_or(text);
    spanned.matches('\n').count()
}

#[cfg(test)]
impl SearchPanel {
    /// Regex, Whole Word and Structural, whether each is on.
    pub(crate) fn structural_options(&self) -> (bool, bool, bool) {
        (self.regex, self.whole_word, self.structural.enabled)
    }

    /// The pattern's language, by name.
    pub(crate) fn structural_language(&self) -> &'static str {
        self.structural.language()
    }

    /// The open language menu's entries, as drawn.
    pub(crate) fn language_menu_items(&self) -> Option<Vec<String>> {
        let (menu, _) = self.structural.menu.as_ref()?;
        let titles = (menu.entries().iter()).filter_map(|entry| match entry {
            MenuEntry::Item { title, .. } => Some(title.to_string()),
            MenuEntry::Separator => None,
        });
        Some(titles.collect())
    }

    /// The error shown under the pattern field, if any.
    pub(crate) fn pattern_error_shown(&self) -> Option<String> {
        let error = self
            .structural
            .error
            .as_ref()
            .filter(|_| self.structural.enabled)?;
        Some(error.to_string())
    }

    /// Whether the last run's pattern compiled.
    pub(crate) fn pattern_compiled(&self) -> Option<bool> {
        Some(self.structural.compiled.as_ref()?.is_ok())
    }

    /// Each shown row's `+N lines`: `None` for a row without one.
    pub(crate) fn more_lines_shown(&self) -> Vec<Option<usize>> {
        (self.rows.iter())
            .map(|row| match *row {
                super::ResultRow::Line(file, line) => self.more_lines(file, line),
                _ => None,
            })
            .collect()
    }

    /// The current generation, whose batches alone are appended.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Appends a structural batch as one of `generation`'s would come in.
    pub(crate) fn append_structural_batch(
        &mut self,
        generation: u64,
        batch: Vec<MatchedFile>,
        cx: &mut Context<Self>,
    ) {
        let batch = (batch.into_iter())
            .map(|matched| ScannedFile {
                matched,
                found: Vec::new(),
            })
            .collect();
        self.append_structural(generation, batch, cx);
    }

    /// Each rewrite row: where it is in the rows, its text, and whether it's
    /// flagged.
    pub(crate) fn rewrites_shown(&self) -> Vec<(usize, String, bool)> {
        (self.rows.iter().enumerate())
            .filter_map(|(ix, row)| {
                let ResultRow::Rewrite(file, line) = *row else {
                    return None;
                };
                let file = &self.files[file];
                let row = self.structural.row_match(&file.path, &file.lines[line])?;
                let rewrite = row.rewrite.as_ref()?;
                Some((ix, rewrite.first_line.clone(), rewrite.flagged))
            })
            .collect()
    }

    /// The error shown under the replace field, if any.
    pub(crate) fn rewrite_error_shown(&self) -> Option<String> {
        let error = self.structural.rewrite_error.as_ref();
        (error.filter(|_| self.structural.enabled && self.replace_offered())).map(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use fe_host::LocalFs;

    use super::*;

    fn pattern(source: &str) -> Pattern {
        let rust = fe_syntax::language_by_name("rust").expect("a default feature of fe-syntax");
        Pattern::compile(rust, source).unwrap()
    }

    #[test]
    fn a_rows_identity_is_of_the_file_as_it_was_scanned() {
        let dir = tempfile::tempdir().unwrap();
        let text =
            |argument: &str| format!("fn a() {{\n    foo(\n        {argument}\n    );\n}}\n");
        let path = dir.path().join("a.rs");
        fs::write(&path, text("one")).unwrap();
        let pattern = pattern("foo($_)");
        let mut files = Vec::new();
        fe_structural::scan(
            dir.path(),
            &pattern,
            None,
            &ScanOptions::default(),
            &PathFilter::default(),
            Arc::new(AtomicBool::new(false)),
            |batch| files.extend(batch),
        );
        // Changed before the rows are made: same length, first line and
        // number of lines.
        fs::write(&path, text("two")).unwrap();
        let file = from_disk(&LocalFs, files.remove(0), &|| false);
        let scanned = match_identity("foo(\n        one\n    )");
        assert_eq!(file.found[0].identity, Some(scanned));
    }

    #[test]
    fn dismissed_files_take_none_of_the_scans_room() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["a.rs", "b.rs", "c.rs"] {
            fs::write(root.join(name), "fn f() { foo(1); foo(2); }\n").unwrap();
        }
        let dismissed: HashSet<PathBuf> = [root.join("a.rs"), root.join("b.rs")].into();
        let options = ScanOptions {
            threads: Some(1),
            max_matches: 2,
            ..ScanOptions::default()
        };
        // A dismissed file with unsaved edits too.
        let dirty = [Dirty {
            path: root.join("a.rs"),
            rel: "a.rs".to_owned(),
            rel_path: "a.rs".into(),
            text: Text::new("fn f() { foo(3); }\n"),
        }];
        for dirty in [&dirty[..0], &dirty[..]] {
            let mut shown = Vec::new();
            let summary = scan_project(
                root,
                (&pattern("foo($A)"), None),
                &options,
                &Default::default(),
                (dirty, &dismissed),
                &LocalFs,
                &Arc::new(AtomicBool::new(false)),
                |batch| shown.extend(batch.into_iter().map(|file| file.matched.file.rel)),
            );
            assert_eq!(shown, ["c.rs"]);
            assert_eq!((summary.files_matched, summary.matches), (1, 2));
            assert!(!summary.truncated);
        }
    }
}
