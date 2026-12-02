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
//! - **No replace**: the replace field and the rows' Replace buttons hide
//!   while Structural is on; rewriting is SS9's.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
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
    FIRST_LINE_BYTES, FileResult, Match, MatchOptions, Pattern, PatternError, PatternErrorKind,
    ScanOptions,
};
use fe_text::Text;
use fe_ui::{
    ActiveTheme as _, MenuEntry, MenuInput, PopupMenu, Role, ToggleButton, UI_SMALL, UiTheme,
    radius,
};
use gpui::{
    Anchor, AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, anchored, deferred,
    div, point, px,
};
use kiln_l10n::tr;

use super::{RunCancel, SearchPanel, Status, bad_glob, drop_bom, field, read_line};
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
    /// in the file: how many lines the match runs on past its first.
    more_lines: HashMap<PathBuf, HashMap<u64, usize>>,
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
        self.more_lines.clear();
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
        self.replace_shown && !self.structural.enabled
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
        // What the running scan still sends is another generation's.
        self.cancel.cancel();
        self.generation += 1;
        self.running = None;
        self.structural.debounce = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            panel.update(cx, |panel, cx| panel.run(cx)).ok();
        }));
    }

    /// Cancels the running search and scans the root for the pattern, with
    /// the include and exclude globs; an empty pattern clears the results,
    /// and one that doesn't compile clears them and says why.
    pub(super) fn run_structural(&mut self, cx: &mut Context<Self>) {
        let generation = self.restart(cx);
        self.notice = None;
        self.structural.debounce = None;
        self.structural.error = None;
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
        self.status = Status::Searching;
        let dirty = self.dirty_buffers(&root, name, cx);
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
                &pattern,
                &options,
                &globs,
                &dirty,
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

    /// Appends `generation`'s files, keeping how many more lines each match
    /// spans, unless it's another generation's.
    fn append_structural(
        &mut self,
        generation: u64,
        batch: Vec<MatchedFile>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation {
            return;
        }
        let mut files = Vec::with_capacity(batch.len());
        for MatchedFile { file, more } in batch {
            for (line, more) in file.lines.iter().zip(more) {
                if more > 0 {
                    (self
                        .structural
                        .more_lines
                        .entry(file.path.clone())
                        .or_default())
                    .insert(match_start(line), more);
                }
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
        let error = self
            .structural
            .error
            .clone()
            .filter(|_| self.structural.enabled)?;
        Some(
            div()
                .flex_none()
                .px_3()
                .pb_1()
                .text_color(ui.error_text)
                .debug_selector(|| "search-pattern-error".into())
                .child(error)
                .into_any_element(),
        )
    }

    /// `+N lines` after the `line`th row of the `file`th file, for a match
    /// that runs on past its first line.
    pub(super) fn more_lines_label(
        &self,
        file: usize,
        line: usize,
        ui: &UiTheme,
    ) -> Option<AnyElement> {
        let lines = self.more_lines(file, line)?;
        Some(
            div()
                .flex_none()
                .text_color(ui.muted_text)
                .text_size(UI_SMALL.size)
                .line_height(UI_SMALL.line_height)
                .child(tr!("workbench-search-more-lines", lines = lines))
                .into_any_element(),
        )
    }

    /// How many lines the `line`th row's match of the `file`th file runs on
    /// past its first, if any.
    fn more_lines(&self, file: usize, line: usize) -> Option<usize> {
        let file = self.files.get(file)?;
        let line = file.lines.get(line)?;
        let more = self.structural.more_lines.get(&file.path)?;
        more.get(&match_start(line)).copied()
    }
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

/// A file's match rows, and for each how many lines its match runs on past
/// its first.
pub(crate) struct MatchedFile {
    pub(crate) file: FileMatches,
    pub(crate) more: Vec<usize>,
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
/// search ends truncated. Stops once `cancel` is set.
#[allow(clippy::too_many_arguments)]
fn scan_project(
    root: &Path,
    pattern: &Pattern,
    options: &ScanOptions,
    (include, exclude): &(Vec<String>, Vec<String>),
    dirty: &[Dirty],
    fs: &dyn FsHost,
    cancel: &Arc<AtomicBool>,
    mut send: impl FnMut(Vec<MatchedFile>),
) -> SearchSummary {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let mut summary = SearchSummary::default();
    fn count(batch: &[MatchedFile], summary: &mut SearchSummary) {
        summary.files_matched += batch.len();
        summary.matches += batch
            .iter()
            .map(|file| file.file.lines.len())
            .sum::<usize>();
    }
    let mut room = options.max_matches;
    let mut memory = Vec::new();
    for buffer in eligible(root, include, exclude, dirty, cancel) {
        if cancelled() || summary.truncated {
            break;
        }
        let source = buffer.text.to_string();
        let mut stop = || cancelled();
        let opts = MatchOptions::default();
        let Ok(found) = pattern.find_in_text_with(&source, &opts, &mut stop) else {
            continue;
        };
        summary.files_searched += 1;
        if found.len() > room {
            summary.truncated = true;
        }
        let kept = &found[..found.len().min(room)];
        room -= kept.len();
        if !kept.is_empty() {
            memory.push(from_memory(buffer, &source, kept));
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
    let skipped: HashSet<&Path> = dirty.iter().map(|buffer| buffer.path.as_path()).collect();
    let unskipped = || filter_of(root, include, exclude.iter().cloned());
    let named = dirty.iter().filter_map(Dirty::named).map(literal_glob);
    let filter = filter_of(root, include, exclude.iter().cloned().chain(named));
    let Ok(filter) = filter.or_else(|_| unskipped()) else {
        return summary;
    };
    // A dirty file no glob names is scanned, its matches dropped as they
    // come: the scan's limit takes as many more as it holds now, and the
    // room is kept here.
    let unnamed = dirty.iter().filter(|buffer| buffer.named().is_none());
    let extra: usize = unnamed
        .map(|buffer| disk_matches(fs, &buffer.path, pattern, cancel))
        .sum();
    let options = ScanOptions {
        max_matches: room.saturating_add(extra),
        ..options.clone()
    };
    let mut cut = false;
    let scanned = fe_structural::scan(
        root,
        pattern,
        None,
        &options,
        &filter,
        cancel.clone(),
        |files| {
            let mut kept = Vec::new();
            for mut file in files {
                if skipped.contains(file.path.as_path()) {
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
            let batch: Vec<MatchedFile> = (kept.into_iter())
                .map(|file| from_disk(fs, file, &cancelled))
                .collect();
            if !batch.is_empty() && !cancelled() {
                count(&batch, &mut summary);
                send(batch);
            }
        },
    );
    summary.files_searched += scanned.files_parsed;
    summary.binary_skipped = scanned.non_utf8;
    summary.errors = scanned.errors;
    summary.truncated = scanned.truncated || cut;
    summary.cancelled = scanned.cancelled;
    summary
}

/// How many matches of `pattern` the file at `path` holds on `fs`: none if
/// it can't be read or isn't UTF-8, as the scan skips it then.
fn disk_matches(fs: &dyn FsHost, path: &Path, pattern: &Pattern, cancel: &AtomicBool) -> usize {
    let Ok((bytes, _)) = fs.read(path) else {
        return 0;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return 0;
    };
    let mut stop = || cancel.load(Ordering::Relaxed);
    let found = pattern.find_in_text_with(text, &MatchOptions::default(), &mut stop);
    found.map_or(0, |found| found.len())
}

/// A dirty buffer's rows for `found`, its matches in its text `source`.
fn from_memory(buffer: &Dirty, source: &str, found: &[Match]) -> MatchedFile {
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
    MatchedFile {
        file: FileMatches {
            path: buffer.path.clone(),
            rel: buffer.rel.clone(),
            lines,
        },
        more,
    }
}

/// A scanned file's rows, each match's line read again on `fs` for its
/// preview. A line that no longer holds its match, the file having changed
/// since, or that can't be read, shows the match's first line alone.
fn from_disk(fs: &dyn FsHost, file: FileResult, cancelled: &dyn Fn() -> bool) -> MatchedFile {
    let source = fs.open_read(&file.path, &OpenRead::NoFollow).ok();
    let mut lines = Vec::with_capacity(file.matches.len());
    let mut more = Vec::with_capacity(file.matches.len());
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
        more.push(row.line_count.saturating_sub(1));
    }
    MatchedFile {
        file: FileMatches {
            path: file.path,
            rel: relative_path(Path::new(""), &file.rel),
            lines,
        },
        more,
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

/// A match's text up to the end of its first line (without the line break,
/// or a `\r` before it), cut to [`FIRST_LINE_BYTES`] on a char boundary, as
/// the scan's rows have it.
fn first_line(text: &str) -> &str {
    let cut = text.floor_char_boundary(FIRST_LINE_BYTES.min(text.len()));
    let first = text[..cut].split('\n').next().unwrap_or_default();
    first.strip_suffix('\r').unwrap_or(first)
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
        self.append_structural(generation, batch, cx);
    }
}
