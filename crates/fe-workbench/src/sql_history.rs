//! Query history: every statement run, and **Database: Query History…**, a
//! picker of them.
//!
//! - **What.** An [`Entry`] a statement: its text (at most [`SQL_CAP`]
//!   bytes), the connection's id and name, when, how long, its rows or the
//!   rows it changed, or the first line of its error. A run a read-only
//!   connection refused, or that was not confirmed on production, ran
//!   nothing and records nothing.
//! - **Recording.** [`follow`] takes a run's events ahead of the results
//!   view and passes them on, so a view closed or rerun loses nothing. A
//!   statement is recorded as it first finishes or fails; one still holding
//!   rows is amended when its last page comes, when a later page fails, or
//!   when ending it rolls back what it wrote.
//! - **Where.** `<state dir>/databases/history.jsonl`, a JSON object a line,
//!   appended to. At [`MAX`] entries it's rewritten with the newest
//!   [`KEEP`]. A line that doesn't parse is skipped. Reads and writes are
//!   off the UI thread, one after another.
//! - **The picker.** Newest first, matched on the statement and the
//!   connection's name. Enter inserts the statement at the caret of the
//!   active SQL editor, or with none, of a new untitled SQL buffer bound to
//!   the entry's connection; alt-enter runs it too.
//! - **`sql.clear_history`** asks, then empties the file.

use std::{
    io::Write as _,
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use fe_buffer::Buffer;
use fe_db::{DbError, Dialect, RunEvent};
use fe_editor::EditorModel;
use fe_gpui::EditorView;
use fe_ui::{ActiveTheme as _, BadgeTone, FamilySlot, FontFamilies, HighlightedLabel};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, Global,
    InteractiveElement as _, IntoElement as _, KeystrokeEvent, ParentElement as _, PromptButton,
    PromptLevel, SharedString, Styled as _, Subscription, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use kiln_core::platform::{
    WriteOptions,
    local_time::{days_from_civil, unix_seconds, utc_rfc3339},
    write_atomic,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{
    ModalId,
    picker::{FilteredRows, joined_label},
};
use serde::{Deserialize, Serialize};

use crate::{
    Workbench,
    databases_store::{Connection, DatabasesStore},
    picker::{Picker, PickerDelegate},
    query_results_view::cut,
    workbench::git_commands::commit_rows,
};

/// The modal layer's id for the history picker.
pub(crate) const HISTORY_PICKER: ModalId = ModalId("sql_history");

/// The most bytes of a statement an entry holds.
pub(crate) const SQL_CAP: usize = 64 * 1024;

/// How many entries the file holds before it's rewritten.
const MAX: usize = 1000;

/// How many of the newest a rewrite keeps.
const KEEP: usize = 800;

/// The most chars of a statement's first line a row shows.
const SHOWN: usize = 200;

/// The prompt's Clear button, after its Cancel.
const CLEAR: usize = 1;

/// One statement run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) sql: String,
    pub(crate) connection: Used,
    /// RFC 3339, UTC.
    pub(crate) at: String,
    pub(crate) elapsed_ms: u64,
    /// The rows loaded of a statement that returns them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) rows: Option<u64>,
    /// More rows than `rows` remained.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) more: bool,
    /// The rows a statement that returns none changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) changed: Option<u64>,
    pub(crate) ok: bool,
    /// The first line of its error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

/// The connection a statement ran against, as it was then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Used {
    pub(crate) id: String,
    pub(crate) name: String,
}

/// The state directory the history is kept under, if not the user's.
#[cfg(test)]
struct StateDir(PathBuf);

#[cfg(test)]
impl Global for StateDir {}

#[cfg(test)]
pub(crate) fn set_state_dir(cx: &mut App, dir: PathBuf) {
    cx.set_global(StateDir(dir));
}

/// The history's file. Under test, none unless a directory is set, so no
/// test touches the user's.
fn history_file(cx: &App) -> Option<PathBuf> {
    #[cfg(test)]
    let dir = cx.try_global::<StateDir>().map(|dir| dir.0.clone());
    #[cfg(not(test))]
    let dir = {
        let _ = cx;
        fe_config::paths::state_dir()
    };
    Some(DatabasesStore::file_in(&dir?).with_file_name(verbatim!("history.jsonl")))
}

/// The caps, if a test lowered them.
#[cfg(test)]
struct Caps {
    max: usize,
    keep: usize,
}

#[cfg(test)]
impl Global for Caps {}

#[cfg(test)]
pub(crate) fn set_caps(cx: &mut App, max: usize, keep: usize) {
    cx.set_global(Caps { max, keep });
}

fn caps(cx: &App) -> (usize, usize) {
    #[cfg(test)]
    if let Some(caps) = cx.try_global::<Caps>() {
        return (caps.max, caps.keep);
    }
    let _ = cx;
    (MAX, KEEP)
}

/// The last read or write queued.
struct Queued(Task<()>);

impl Global for Queued {}

/// Runs `job` off this thread, after those queued before it.
fn queue<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
    cx: &mut App,
) -> async_channel::Receiver<T> {
    let before = (cx.has_global::<Queued>()).then(|| cx.remove_global::<Queued>().0);
    let (sender, receiver) = async_channel::bounded(1);
    let task = cx.background_spawn(async move {
        if let Some(before) = before {
            before.await;
        }
        _ = sender.try_send(job());
    });
    cx.set_global(Queued(task));
    receiver
}

/// Records `entry`.
pub(crate) fn record(entry: Entry, cx: &mut App) {
    let Some(file) = history_file(cx) else {
        return;
    };
    let (max, keep) = caps(cx);
    queue(
        move || {
            if let Err(error) = append(&file, &entry, max, keep) {
                log::warn!("query history: can't save {}: {error}", file.display());
            }
        },
        cx,
    );
}

/// Puts `new` in place of the entry `old`, if it's still kept.
fn amend(old: Entry, new: Entry, cx: &mut App) {
    let Some(file) = history_file(cx) else {
        return;
    };
    queue(
        move || {
            if let Err(error) = replace(&file, &old, &new) {
                log::warn!("query history: can't save {}: {error}", file.display());
            }
        },
        cx,
    );
}

impl Entry {
    /// `sql`, run against `connection` just now, with no outcome yet.
    pub(crate) fn new(sql: &str, connection: &Connection, elapsed: Duration) -> Self {
        Self {
            sql: sql[..sql.floor_char_boundary(SQL_CAP)].to_owned(),
            connection: Used {
                id: connection.id.clone(),
                name: connection.name.clone(),
            },
            at: utc_rfc3339(SystemTime::now()),
            elapsed_ms: millis(elapsed),
            rows: None,
            more: false,
            changed: None,
            ok: true,
            error: None,
        }
    }

    /// Ends it in `error`, keeping its first line, and no rows.
    fn fail(&mut self, error: &str) {
        (self.rows, self.more, self.changed, self.ok) = (None, false, None, false);
        self.error = Some(error.lines().next().unwrap_or_default().to_owned());
    }
}

fn millis(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

/// Records each statement of the run of `sql` against `connection` as its
/// `events` come, and passes them on: whether or not they're read.
pub(crate) fn follow(
    events: async_channel::Receiver<RunEvent>,
    sql: String,
    connection: &Connection,
    cx: &mut App,
) -> async_channel::Receiver<RunEvent> {
    let (forward, forwarded) = async_channel::unbounded();
    let mut follower = Follower {
        statements: fe_db::statements(&sql, Dialect::Sqlite)
            .into_iter()
            .map(|statement| statement.range)
            .collect(),
        sql,
        connection: connection.clone(),
        running: None,
    };
    cx.spawn(async move |cx| {
        while let Ok(event) = events.recv().await {
            cx.update(|cx| follower.event(&event, cx));
            let finished = event == RunEvent::Finished;
            _ = forward.try_send(event);
            if finished {
                return;
            }
        }
    })
    .detach();
    forwarded
}

/// What [`follow`] knows of a run.
struct Follower {
    sql: String,
    /// Each statement's bytes in `sql`.
    statements: Vec<Range<usize>>,
    connection: Connection,
    running: Option<Running>,
}

/// The statement that last started.
struct Running {
    index: usize,
    started: Instant,
    /// The rows it has returned.
    rows: u64,
    /// Its entry, once it's recorded.
    recorded: Option<Entry>,
}

impl Follower {
    fn statement(&self, index: usize) -> &str {
        (self.statements.get(index))
            .and_then(|range| self.sql.get(range.clone()))
            .unwrap_or_default()
    }

    fn event(&mut self, event: &RunEvent, cx: &mut App) {
        match event {
            RunEvent::StatementStarted { index, .. } => {
                self.running = Some(Running {
                    index: *index,
                    started: Instant::now(),
                    rows: 0,
                    recorded: None,
                });
            }
            RunEvent::Rows(page) => {
                if let Some(running) = &mut self.running {
                    running.rows += page.len() as u64;
                }
            }
            RunEvent::StatementDone {
                changed,
                elapsed,
                more,
            } => {
                let Some(running) = &self.running else {
                    return;
                };
                let (index, rows) = (running.index, running.rows);
                // A page between the first and the last changes nothing.
                if running.recorded.is_some() && *more {
                    return;
                }
                let statement = self.statement(index);
                let mut entry = Entry::new(statement, &self.connection, *elapsed);
                match changed {
                    Some(changed) => entry.changed = Some(*changed),
                    None => (entry.rows, entry.more) = (Some(rows), *more),
                }
                self.put(entry, cx);
            }
            RunEvent::Error { index, error } => {
                // A statement the run was ended before it started didn't run.
                let Some(running) = (self.running.as_ref()).filter(|r| r.index == *index) else {
                    return;
                };
                let statement = self.statement(*index);
                // Letting go of a query's rows is no failure of it; of a
                // write's, it rolls the write back.
                if running.recorded.is_some()
                    && *error == DbError::Interrupted
                    && fe_db::effect(statement, Dialect::Sqlite).is_read_only()
                {
                    return;
                }
                let elapsed = running.started.elapsed();
                let mut entry = Entry::new(statement, &self.connection, elapsed);
                entry.fail(&error.to_string());
                self.put(entry, cx);
            }
            RunEvent::Columns(_) | RunEvent::Finished => {}
        }
    }

    /// Records the running statement's `entry`, or amends the one it has,
    /// which keeps its time.
    fn put(&mut self, mut entry: Entry, cx: &mut App) {
        let Some(running) = &mut self.running else {
            return;
        };
        match running.recorded.take() {
            Some(old) => {
                entry.at.clone_from(&old.at);
                amend(old, entry.clone(), cx);
            }
            None => record(entry.clone(), cx),
        }
        running.recorded = Some(entry);
    }
}

/// The lines of `file` that are entries, oldest first, each with its entry;
/// and whether the file ends partway through a line.
fn lines(file: &Path) -> std::io::Result<(Vec<(String, Entry)>, bool)> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let lines = bytes
        .split(|&byte| byte == b'\n')
        .filter_map(|line| {
            let entry = serde_json::from_slice(line).ok()?;
            Some((String::from_utf8_lossy(line).into_owned(), entry))
        })
        .collect();
    let partial = bytes.last().is_some_and(|&byte| byte != b'\n');
    Ok((lines, partial))
}

/// Appends `entry` to `file`; at `max` entries, rewrites it with the newest
/// `keep`.
fn append(file: &Path, entry: &Entry, max: usize, keep: usize) -> std::io::Result<()> {
    let json = serde_json::to_string(entry).map_err(std::io::Error::other)?;
    let (lines, partial) = lines(file)?;
    let options = WriteOptions {
        create_dirs: true,
        ..WriteOptions::default()
    };
    if lines.len() + 1 >= max {
        let all: Vec<&str> = (lines.iter().map(|(line, _)| line.as_str()))
            .chain([json.as_str()])
            .collect();
        let mut kept = all[all.len().saturating_sub(keep)..].join("\n");
        kept.push('\n');
        return write_atomic(file, kept.as_bytes(), options);
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut line = String::new();
    if partial {
        line.push('\n');
    }
    line.push_str(&json);
    line.push('\n');
    let mut to = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    to.write_all(line.as_bytes())
}

/// Rewrites `file` with `new` where `old` is.
fn replace(file: &Path, old: &Entry, new: &Entry) -> std::io::Result<()> {
    let (mut lines, _) = lines(file)?;
    let Some(at) = lines.iter().rposition(|(_, entry)| entry == old) else {
        return Ok(());
    };
    lines[at].0 = serde_json::to_string(new).map_err(std::io::Error::other)?;
    let mut all = String::new();
    for (line, _) in &lines {
        all.push_str(line);
        all.push('\n');
    }
    write_atomic(file, all.as_bytes(), WriteOptions::default())
}

/// The history, newest first, read after the writes queued before.
pub(crate) fn load(cx: &mut App) -> Task<Vec<Entry>> {
    let loaded = history_file(cx).map(|file| {
        queue(
            move || match lines(&file) {
                Ok((lines, _)) => lines.into_iter().rev().map(|(_, entry)| entry).collect(),
                Err(error) => {
                    log::warn!("query history: can't read {}: {error}", file.display());
                    Vec::new()
                }
            },
            cx,
        )
    });
    cx.background_spawn(async move {
        match loaded {
            Some(loaded) => loaded.recv().await.unwrap_or_default(),
            None => Vec::new(),
        }
    })
}

/// Empties the history.
fn clear(cx: &mut App) {
    let Some(file) = history_file(cx) else {
        return;
    };
    queue(
        move || {
            let options = WriteOptions {
                create_dirs: true,
                ..WriteOptions::default()
            };
            if let Err(error) = write_atomic(&file, b"", options) {
                log::warn!("query history: can't clear {}: {error}", file.display());
            }
        },
        cx,
    );
}

/// The seconds since the epoch of `at`, as [`utc_rfc3339`] writes it.
fn seconds_at(at: &str) -> Option<i64> {
    let field = |from: usize, to: usize| at.get(from..to)?.parse::<u32>().ok();
    let days = days_from_civil(i64::from(field(0, 4)?), field(5, 7)?, field(8, 10)?);
    let time = field(11, 13)? * 3600 + field(14, 16)? * 60 + field(17, 19)?;
    Some(days * 86_400 + i64::from(time))
}

/// What a row says of how `entry`'s statement ended.
fn outcome(entry: &Entry) -> SharedString {
    if !entry.ok {
        return tr!("workbench-sql-history-failed");
    }
    match (entry.rows, entry.changed) {
        (Some(rows), _) if entry.more => tr!("workbench-sql-history-rows-more", rows = rows),
        (Some(rows), _) => tr!("workbench-sql-history-rows", count = rows, rows = rows),
        (None, changed) => {
            let changed = changed.unwrap_or_default();
            tr!(
                "workbench-sql-results-changed",
                count = changed,
                rows = changed
            )
        }
    }
}

/// `statement` ending in `;`.
fn terminated(statement: &str) -> String {
    let statement = statement.trim_end();
    match statement.ends_with(';') {
        true => statement.to_owned(),
        false => format!("{statement};"),
    }
}

/// An entry as the picker shows it.
struct Row {
    entry: Entry,
    /// The statement's first line.
    first: String,
    /// What the query matches: the statement on one line, then the
    /// connection's name.
    matched: String,
    age: String,
    outcome: SharedString,
}

impl Row {
    fn new(entry: Entry, now: i64) -> Self {
        let first = cut(entry.sql.lines().next().unwrap_or_default(), SHOWN);
        let statement: String = (entry.sql.chars())
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let matched = format!(verbatim!("{} {}"), statement, entry.connection.name);
        let age = seconds_at(&entry.at).map_or_else(String::new, |at| commit_rows::ago(now - at));
        let outcome = outcome(&entry);
        Self {
            entry,
            first,
            matched,
            age,
            outcome,
        }
    }
}

/// The history, matched against the query.
pub(crate) struct HistoryPicker {
    workbench: WeakEntity<Workbench>,
    /// The SQL editor a statement goes into, if one was active.
    editor: Option<WeakEntity<EditorView>>,
    /// Focused before it opened.
    previous_focus: Option<FocusHandle>,
    rows: FilteredRows<Row>,
    query: String,
    loaded: bool,
    /// The statement confirmed is run too.
    run: bool,
    _load: Option<Task<()>>,
    /// Takes alt-enter, which no command has here.
    _keys: Option<Subscription>,
}

impl HistoryPicker {
    fn refilter(&mut self, cx: &mut Context<Picker<Self>>) {
        self.rows.refilter(&self.query, |row| &row.matched);
        Picker::defer_matches_updated(cx, true);
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }

    /// Reads the history, and listens for alt-enter.
    fn opened(&mut self, cx: &mut Context<Picker<Self>>) {
        let entries = load(cx);
        self._load = Some(cx.spawn(async move |picker, cx| {
            let entries = entries.await;
            (picker.update(cx, |picker, cx| {
                let now = unix_seconds(SystemTime::now());
                let rows = entries.into_iter().map(|entry| Row::new(entry, now));
                picker.delegate.rows.set_rows(rows.collect());
                picker.delegate.loaded = true;
                picker.delegate.refilter(cx);
            }))
            .ok();
        }));
        let picker = cx.weak_entity();
        self._keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if let Some(picker) = picker.upgrade() {
                alt_enter(&picker, event, window, cx);
            }
        }));
    }
}

/// Runs the selected statement, if `event` is alt-enter in `picker`.
fn alt_enter(
    picker: &Entity<Picker<HistoryPicker>>,
    event: &KeystrokeEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let key = &event.keystroke;
    let alt = gpui::Modifiers::alt();
    if key.key != verbatim!("enter")
        || key.modifiers != alt
        || !picker.focus_handle(cx).contains_focused(window, cx)
    {
        return;
    }
    cx.stop_propagation();
    picker.update(cx, |picker, cx| {
        picker.delegate.run = true;
        picker.confirm(picker.selected(), window, cx);
    });
}

impl PickerDelegate for HistoryPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.query = query;
        self.refilter(cx);
    }

    fn match_count(&self) -> usize {
        self.rows.matches().len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        self.rows.matches()[ix].0.to_string().into()
    }

    fn rows_fill_width(&self) -> bool {
        true
    }

    /// The statement's first line, then its connection, age and outcome.
    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let code = (cx.try_global::<FontFamilies>().cloned().unwrap_or_default())
            .family(FamilySlot::Code, cx);
        let (_, matched) = &self.rows.matches()[ix];
        let row = self.rows.row(ix);
        let marks = (row.first.char_indices().enumerate())
            .filter(|(at, _)| matched.binary_search(at).is_ok())
            .map(|(_, (start, c))| start..start + c.len_utf8())
            .collect();
        let statement = HighlightedLabel::new(row.first.clone(), marks, &ui);
        let detail = [row.entry.connection.name.as_str(), &row.age]
            .into_iter()
            .filter(|part| !part.is_empty())
            .flat_map(|part| [part, verbatim!(" · ")])
            .collect::<String>();
        let error = BadgeTone::Error.colors(&cx.theme().colors).0;
        let failed = !row.entry.ok;
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(code)
                    .child(statement),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(ui.muted_text)
                    .child(detail)
                    .child(
                        div()
                            .debug_selector(|| {
                                format!(verbatim!("sql-history-outcome:{}"), row.outcome)
                            })
                            .when(failed, |outcome| outcome.text_color(error))
                            .child(row.outcome.clone()),
                    ),
            )
            .into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let row = self.rows.row(ix);
        joined_label([
            row.first.as_str(),
            &row.entry.connection.name,
            &row.age,
            &row.outcome,
        ])
    }

    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let run = std::mem::take(&mut self.run);
        let Some(entry) = self.rows.get(ix).map(|row| row.entry.clone()) else {
            return false;
        };
        self.restore_focus(window, cx);
        let (workbench, editor) = (self.workbench.clone(), self.editor.take());
        // After this update: the picker is still in the modal layer.
        window.defer(cx, move |window, cx| {
            workbench
                .update(cx, |workbench, cx| {
                    let editor = editor.and_then(|editor| editor.upgrade());
                    workbench.use_statement(entry, editor, run, window, cx);
                })
                .ok();
        });
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.restore_focus(window, cx);
    }

    fn status(&self) -> Option<SharedString> {
        if !self.loaded {
            None
        } else if self.rows.rows().is_empty() {
            Some(tr!("workbench-sql-history-empty"))
        } else if self.rows.matches().is_empty() {
            Some(tr!("workbench-sql-history-no-match"))
        } else {
            None
        }
    }
}

impl Workbench {
    /// `sql.history`: the statements run, newest first.
    pub(crate) fn show_query_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_remote_databases(cx) {
            return;
        }
        self.dismiss_palette(window, cx);
        let editor = self
            .active_editor(cx)
            .cloned()
            .filter(|editor| self.is_sql_editor(editor, cx) && !editor.read(cx).is_read_only());
        let delegate = HistoryPicker {
            workbench: cx.weak_entity(),
            editor: editor.map(|editor| editor.downgrade()),
            previous_focus: window.focused(cx),
            rows: FilteredRows::default(),
            query: String::new(),
            loaded: false,
            run: false,
            _load: None,
            _keys: None,
        };
        let picker = cx.new(|cx| {
            let placeholder = text!("workbench-sql-history-placeholder");
            Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx)
        });
        picker.update(cx, |picker, cx| {
            picker.delegate.opened(cx);
            picker.show(window, cx);
        });
        (self.shell().clone()).update(cx, |shell, cx| {
            shell.show_modal(HISTORY_PICKER, picker, window, cx)
        });
    }

    /// Inserts `entry`'s statement at the caret of `editor`, or with none,
    /// of a new untitled SQL buffer bound to its connection; and runs it if
    /// `run`.
    fn use_statement(
        &mut self,
        entry: Entry,
        editor: Option<Entity<EditorView>>,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = match editor {
            Some(editor) => editor,
            None => {
                let pane = self.pane().clone();
                let model = EditorModel::new(Buffer::new(""), None);
                pane.update(cx, |pane, cx| {
                    pane.add(model, cx);
                    pane.activate(pane.tabs().len() - 1, window, cx);
                });
                let Some(editor) = self.active_editor(cx).cloned() else {
                    return;
                };
                editor.update(cx, |editor, cx| editor.set_language(Some("sql"), cx));
                // Bound even if the connection has gone: it stays a SQL
                // editor, and a run asks for another.
                self.set_sql_connection(&editor, &entry.connection.id, cx);
                editor
            }
        };
        let statement = terminated(&entry.sql);
        let inserted = format!(verbatim!("{}\n"), statement);
        editor.update(cx, |editor, cx| {
            let at = editor.model().primary_selection().head();
            let end = at + inserted.len();
            editor.edit_and_reveal(|_| vec![(at..at, inserted)], cx);
            editor.select_and_reveal(end..end, cx);
        });
        window.focus(&editor.focus_handle(cx), cx);
        if run {
            self.run_statements(&editor, statement, window, cx);
        }
    }

    /// `sql.clear_history`: asks, then empties the history.
    pub(crate) fn clear_query_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_remote_databases(cx) {
            return;
        }
        let cancel = tr!("kiln-ui-cancel").to_string();
        let clear_button = tr!("workbench-sql-history-clear").to_string();
        let answer = window.prompt(
            PromptLevel::Warning,
            &tr!("workbench-sql-history-clear-title"),
            None,
            // Cancel first and not a cancel button: Enter's and Escape's.
            &[PromptButton::ok(cancel), PromptButton::new(clear_button)],
            cx,
        );
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(CLEAR) {
                cx.update(clear);
            }
        })
        .detach();
    }
}

#[cfg(test)]
impl Workbench {
    /// The history picker in the modal layer, if it's the modal showing.
    pub(crate) fn history_picker(&self, cx: &App) -> Option<Entity<Picker<HistoryPicker>>> {
        let layer = self.shell().read(cx).modals().read(cx);
        layer.modal().filter(|id| *id == HISTORY_PICKER)?;
        layer.modal_view()?.clone().downcast().ok()
    }
}

#[cfg(test)]
impl HistoryPicker {
    /// The matches: each statement's first line, connection and outcome.
    pub(crate) fn shown(&self) -> Vec<(String, String, String)> {
        (0..self.rows.matches().len())
            .map(|ix| {
                let row = self.rows.row(ix);
                let name = row.entry.connection.name.clone();
                (row.first.clone(), name, row.outcome.to_string())
            })
            .collect()
    }

    pub(crate) fn loaded(&self) -> bool {
        self.loaded
    }
}
