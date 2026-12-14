//! Running SQL from an editor against a saved connection
//! ([`crate::databases_store`]), its results in a view below
//! ([`crate::query_results_view`]).
//!
//! - **The gate.** An editor on a `.sql` file (any case), or whose language
//!   is SQL, has the key context flag [`FLAG`]; that needs no SQL grammar
//!   installed. A remote window flags none, as it runs no SQL.
//! - **The file's connection.** `sql.choose_connection` picks one of the
//!   saved connections, or adds a SQLite file, for the active SQL editor's
//!   file: kept by its canonical path in the store, or for an untitled
//!   buffer, in memory for its editor. The status bar shows it, or that
//!   there's none, for the active SQL editor ([`STATUS_ITEM`]); a click on
//!   it chooses. A run with none chosen chooses first, then runs.
//! - **`sql.run`** runs the statement at the primary caret
//!   ([`fe_db::statement_at`]), or the statements the primary selection
//!   covers ([`fe_db::statements_in`]), in the view below the editor, split
//!   off if there's none, focus staying in the editor. No statement there
//!   says so. Query History's alt-enter runs its statement the same way
//!   ([`crate::sql_history`], which lists what ran).
//! - **Read-only and production.** Before a run, its statements are
//!   classified ([`fe_db::effect`], an unrecognized one counting as a
//!   write). On a read-only connection, one that writes refuses the whole
//!   run, naming it. Else on a production connection, any that write ask
//!   first, the destructive ones listed first, Cancel the default. The
//!   flags are read again once the database is open, just before the run
//!   ([`crate::query_results_view`]), as they may have changed meanwhile.
//! - **The flags.** `database.toggle_read_only` and
//!   `database.toggle_production` set them (`databases_panel.rs`). Turning
//!   read-only off waits for a running query.
//! - **`sql.cancel`** stops the statement running in the active results
//!   view, or the active editor's.
//! - **`database.open_table`** runs `SELECT *` of the table or view
//!   selected in the Databases panel, in a view of its own: no buffer.

use std::{collections::HashMap, future::Future, path::PathBuf, time::Duration};

use fe_db::{Destructive, Dialect, Effect};
use fe_gpui::EditorView;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, Focusable as _, IntoElement as _,
    ParentElement as _, PromptButton, PromptLevel, SharedString, Styled as _, Task, WeakEntity,
    Window, div,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{ItemId, ModalId, StatusSide, StatusTone, picker::joined_label};

use crate::{
    Direction, Pane, Workbench,
    databases_panel::Node,
    databases_store::{self, Connection, Engine},
    pane::file_name,
    picker::{Picker, PickerDelegate},
    query_results_view::{
        FIRST_LINE, QueryResultsView, Request, Source, cut, run_in_progress, view_of,
    },
    workbench::toast::Toast,
};

/// The key context flag of a SQL editor.
pub(crate) const FLAG: &str = verbatim!("sql");

/// The status bar item naming the active SQL editor's connection.
pub(crate) const STATUS_ITEM: &str = verbatim!("sql.connection");

/// Right of the language server's, as the notebook's kernel is.
const STATUS_PRIORITY: i32 = -1;

/// The modal layer's id for the connection picker.
pub(crate) const CONNECTION_PICKER: ModalId = ModalId("sql_connection");

/// `sql.choose_connection`, which the status item runs.
const CHOOSE: &str = "sql.choose_connection";

/// Whether `view` is a SQL editor: its file ends `.sql`, or its language
/// is SQL.
pub(crate) fn is_sql(view: &EditorView) -> bool {
    let by_path = (view.model().path())
        .and_then(|path| path.extension())
        .is_some_and(|extension| extension.eq_ignore_ascii_case(verbatim!("sql")));
    by_path || (view.syntax()).is_some_and(|syntax| syntax.language().name() == verbatim!("sql"))
}

/// The most writing statements the production prompt lists.
const LISTED: usize = 5;

/// The production prompt's Run button, after its Cancel.
const RUN: usize = 1;

/// How often a toggle looks whether the running query is over.
const WAIT: Duration = Duration::from_millis(100);

/// What choosing a connection runs.
#[derive(Clone, Debug)]
pub(crate) enum Then {
    Nothing,
    /// The statement at the caret, or the selection's.
    AtCaret,
    /// These statements.
    Statement(String),
}

/// A window's SQL state.
#[derive(Default)]
pub(crate) struct SqlState {
    /// Untitled editors' connections, by editor.
    untitled: HashMap<EntityId, String>,
    /// Whether each open editor was last given the [`FLAG`].
    flagged: HashMap<EntityId, bool>,
    /// Editors' paths, canonical.
    canonical: HashMap<PathBuf, PathBuf>,
    /// What the status item says, as last set.
    status: Option<(SharedString, bool)>,
    /// Connections to make writable once their running query is over.
    waiting: HashMap<String, Task<()>>,
}

/// What a connection's flags say of a run.
#[derive(Debug)]
pub(crate) enum Verdict {
    Run,
    /// The user said to run it on production.
    Confirmed,
    /// Statement `index` writes, on a read-only connection.
    Refuse {
        index: usize,
        message: String,
    },
    /// These statements write, on a production connection.
    Ask(Vec<String>),
}

/// Why a read-only connection refuses statement `number`.
fn refusal(number: usize, statement: &str, effect: Effect) -> String {
    if effect == Effect::Unknown {
        return tr!("workbench-sql-read-only-unknown", number = number).to_string();
    }
    let kind = fe_db::kind(statement, Dialect::Sqlite);
    let article = match kind.starts_with(['A', 'E', 'I', 'O', 'U']) {
        true => verbatim!("an"),
        false => verbatim!("a"),
    };
    tr!(
        "workbench-sql-read-only",
        number = number,
        article = article,
        kind = kind
    )
    .to_string()
}

/// A writing statement as the production prompt lists it: its first line,
/// after why it's destructive if it is.
fn listed(statement: &str, effect: Effect) -> String {
    let line = statement.lines().next().unwrap_or_default();
    let line = cut(line.trim_end().trim_end_matches(';').trim_end(), FIRST_LINE);
    let Effect::Destructive(why) = effect else {
        return line;
    };
    let kind = fe_db::kind(statement, Dialect::Sqlite);
    let listed = match why {
        Destructive::DeleteWithoutWhere | Destructive::UpdateWithoutWhere => tr!(
            "workbench-sql-production-without-where",
            kind = kind,
            statement = line
        ),
        Destructive::AlterDrop => tr!(
            "workbench-sql-production-alter-drop",
            kind = kind,
            statement = line
        ),
        Destructive::Drop | Destructive::Truncate => tr!(
            "workbench-sql-production-destructive",
            kind = kind,
            statement = line
        ),
    };
    listed.to_string()
}

/// What `connection`'s flags say of running `sql`.
pub(crate) fn verdict(connection: &Connection, sql: &str) -> Verdict {
    let writes: Vec<(usize, &str, Effect)> = (fe_db::statements(sql, Dialect::Sqlite).iter())
        .enumerate()
        .map(|(index, statement)| {
            let text = statement.text(sql);
            (index, text, fe_db::effect(text, Dialect::Sqlite))
        })
        .filter(|(_, _, effect)| !effect.is_read_only())
        .collect();
    let Some(&(index, text, effect)) = writes.first() else {
        return Verdict::Run;
    };
    if connection.read_only {
        let message = refusal(index + 1, text, effect);
        return Verdict::Refuse { index, message };
    }
    if !connection.production {
        return Verdict::Run;
    }
    let (destructive, others): (Vec<_>, Vec<_>) =
        (writes.into_iter()).partition(|(_, _, effect)| matches!(effect, Effect::Destructive(_)));
    let lines = (destructive.into_iter().chain(others))
        .map(|(_, text, effect)| listed(text, effect))
        .collect();
    Verdict::Ask(lines)
}

/// Asks whether to run statements that write, `lines`, on the production
/// connection named `connection`: true only on Run.
pub(crate) fn ask(
    connection: &str,
    lines: &[String],
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = bool> + use<> {
    let cancel = tr!("kiln-ui-cancel").to_string();
    let run = tr!("workbench-sql-production-run").to_string();
    let answer = window.prompt(
        PromptLevel::Warning,
        &tr!("workbench-sql-production-title"),
        Some(&detail(connection, lines)),
        // Cancel first and not a cancel button: Enter's and Escape's.
        &[PromptButton::ok(cancel), PromptButton::new(run)],
        cx,
    );
    async move { answer.await == Ok(RUN) }
}

/// The production prompt's detail: the connection, then the first
/// [`LISTED`] of `lines` and how many more there are.
fn detail(connection: &str, lines: &[String]) -> String {
    let more = lines.len().saturating_sub(LISTED);
    let more = (more > 0).then(|| tr!("workbench-sql-production-more", count = more).to_string());
    std::iter::once(connection.to_owned())
        .chain(lines.iter().take(LISTED).cloned())
        .chain(more)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `SELECT` that opens a table: every row of `table` in `db`.
fn select_all(db: &str, table: &str) -> String {
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    [
        verbatim!("SELECT * FROM "),
        &quoted(db),
        ".",
        &quoted(table),
    ]
    .concat()
}

impl Workbench {
    /// After each frame's render: flags SQL editors, and names the active
    /// one's connection on the status bar.
    pub(crate) fn follow_sql(&mut self, cx: &mut Context<Self>) {
        let remote = self.is_remote(cx);
        let editors = self.open_editors(cx);
        (self.sql.flagged).retain(|id, _| editors.iter().any(|e| e.entity_id() == *id));
        for editor in editors {
            let sql = !remote && self.is_sql_editor(&editor, cx);
            if self.sql.flagged.insert(editor.entity_id(), sql) != Some(sql) {
                editor.update(cx, |editor, cx| editor.set_key_context_flag(FLAG, sql, cx));
            }
        }
        let status = match self.active_editor(cx).cloned() {
            Some(editor) if !remote && self.is_sql_editor(&editor, cx) => {
                Some(match self.sql_connection(&editor, cx) {
                    Some(connection) => {
                        (SharedString::from(connection.name), connection.production)
                    }
                    None => (tr!("workbench-sql-no-connection"), false),
                })
            }
            _ => None,
        };
        if self.sql.status == status {
            return;
        }
        self.sql.status = status.clone();
        self.status_bar()
            .clone()
            .update(cx, |bar, cx| match status {
                Some((text, production)) => {
                    let tooltip = fe_command::l10n::command_label(CHOOSE, "");
                    let item = kiln_shell::StatusItem::new(
                        STATUS_ITEM,
                        StatusSide::Right,
                        STATUS_PRIORITY,
                        text,
                    )
                    .icon(fe_ui::Icon::Database)
                    .tone(match production {
                        true => StatusTone::Warning,
                        false => StatusTone::Default,
                    })
                    .tooltip(tooltip)
                    .command(fe_command::Invocation::of(CHOOSE).expect("a valid command id"));
                    bar.set_item(item, cx);
                }
                None => bar.remove_item(STATUS_ITEM, cx),
            });
    }

    /// Whether `editor` is a SQL editor ([`is_sql`]), or an untitled one
    /// bound to a connection, as Query History opens where no SQL grammar
    /// is installed.
    pub(crate) fn is_sql_editor(&self, editor: &Entity<EditorView>, cx: &App) -> bool {
        let view = editor.read(cx);
        is_sql(view)
            || view.model().path().is_none() && self.sql.untitled.contains_key(&editor.entity_id())
    }

    /// `path` canonical, as connections are kept by.
    fn canonical_sql_path(&mut self, path: &std::path::Path) -> PathBuf {
        if let Some(canonical) = self.sql.canonical.get(path) {
            return canonical.clone();
        }
        let canonical = dunce::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        (self.sql.canonical).insert(path.to_owned(), canonical.clone());
        canonical
    }

    /// The connection chosen for `editor`'s file, or for it if untitled.
    pub(crate) fn sql_connection(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut App,
    ) -> Option<Connection> {
        let store = databases_store::store(cx);
        let path = editor.read(cx).model().path().map(ToOwned::to_owned);
        let store = store.read(cx);
        match path {
            Some(path) => {
                let path = self.canonical_sql_path(&path);
                store.file_connection(&path).cloned()
            }
            None => {
                let id = self.sql.untitled.get(&editor.entity_id())?;
                store.connection(id).cloned()
            }
        }
    }

    /// Chooses connection `id` for `editor`'s file, or for it if untitled.
    pub(crate) fn set_sql_connection(
        &mut self,
        editor: &Entity<EditorView>,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let path = editor.read(cx).model().path().map(ToOwned::to_owned);
        match path {
            Some(path) => {
                let path = self.canonical_sql_path(&path);
                let store = databases_store::store(cx);
                store.update(cx, |store, cx| store.set_file_connection(path, id, cx));
            }
            None => {
                (self.sql.untitled).insert(editor.entity_id(), id.to_owned());
            }
        }
        cx.notify();
    }

    /// The active editor, if it's a SQL editor in a local window; in a
    /// remote one, its notice, and `None`.
    fn active_sql_editor(&mut self, cx: &mut Context<Self>) -> Option<Entity<EditorView>> {
        if self.refuse_remote_databases(cx) {
            return None;
        }
        let editor = self.active_editor(cx).cloned()?;
        self.is_sql_editor(&editor, cx).then_some(editor)
    }

    /// `sql.choose_connection`: the connection picker for the active SQL
    /// editor, which runs `then` once one is chosen.
    pub(crate) fn choose_sql_connection(
        &mut self,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_sql_editor(cx) else {
            return;
        };
        let current = self.sql_connection(&editor, cx).map(|c| c.id);
        let store = databases_store::store(cx);
        let delegate = ConnectionPicker {
            workbench: cx.weak_entity(),
            editor: editor.downgrade(),
            connections: store.read(cx).connections().to_vec(),
            current,
            matches: Vec::new(),
            then,
        };
        self.dismiss_palette(window, cx);
        let picker = cx.new(|cx| {
            let mut picker = Picker::new(
                delegate,
                text!("workbench-sql-choose-placeholder"),
                fe_ui::ui_theme(cx),
                cx,
            );
            picker.delegate.update_matches(String::new(), cx);
            picker
        });
        picker.update(cx, |picker, cx| picker.show(window, cx));
        (self.shell().clone()).update(cx, |shell, cx| {
            shell.show_modal(CONNECTION_PICKER, picker, window, cx)
        });
    }

    /// `sql.run`: runs the statement at the active SQL editor's primary
    /// caret, or the statements its primary selection covers, against its
    /// file's connection, choosing one first if it has none.
    pub(crate) fn run_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_sql_editor(cx) else {
            return;
        };
        let (text, selection) = {
            let model = editor.read(cx).model();
            (model.text().to_string(), model.primary_selection())
        };
        let statements = match selection.range.is_empty() {
            true => fe_db::statement_at(&text, selection.head(), Dialect::Sqlite)
                .into_iter()
                .collect(),
            false => fe_db::statements_in(&text, selection.range.clone(), Dialect::Sqlite),
        };
        if statements.is_empty() {
            let notice = Toast::info(tr!("workbench-sql-no-statement"));
            self.toasts.update(cx, |layer, cx| layer.push(notice, cx));
            return;
        }
        if self.sql_connection(&editor, cx).is_none() {
            self.choose_sql_connection(Then::AtCaret, window, cx);
            return;
        }
        // Each statement as it's run, one to a line, each ending its own.
        let sql = (statements.iter())
            .map(|statement| {
                let text = statement.text(&text).trim_end();
                match text.ends_with(';') {
                    true => text.to_owned(),
                    false => format!("{text};"),
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.run_statements(&editor, sql, window, cx);
    }

    /// Runs `sql` for `editor`, as its connection's flags allow; with none
    /// chosen, chooses first.
    pub(crate) fn run_statements(
        &mut self,
        editor: &Entity<EditorView>,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(connection) = self.sql_connection(editor, cx) else {
            self.choose_sql_connection(Then::Statement(sql), window, cx);
            return;
        };
        match verdict(&connection, &sql) {
            Verdict::Ask(lines) => self.confirm_run(editor, connection, sql, &lines, window, cx),
            verdict => self.run_for_editor(editor, connection, sql, verdict, window, cx),
        }
    }

    /// Asks before `sql` writes to production `connection`, listing `lines`,
    /// and runs it only on Run.
    fn confirm_run(
        &mut self,
        editor: &Entity<EditorView>,
        connection: Connection,
        sql: String,
        lines: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = ask(&connection.name, lines, window, cx);
        let editor = editor.downgrade();
        cx.spawn_in(window, async move |workbench, cx| {
            if !answer.await {
                return;
            }
            workbench
                .update_in(cx, |workbench, window, cx| {
                    let Some(editor) = editor.upgrade() else {
                        return;
                    };
                    let store = databases_store::store(cx);
                    // As it is now: it may have turned read-only since.
                    let now = store.read(cx).connection(&connection.id).cloned();
                    let connection = now.unwrap_or(connection);
                    let verdict = verdict(&connection, &sql);
                    // What would ask has been answered.
                    let verdict = match verdict {
                        Verdict::Ask(_) => Verdict::Confirmed,
                        verdict => verdict,
                    };
                    workbench.run_for_editor(&editor, connection, sql, verdict, window, cx);
                })
                .ok();
        })
        .detach();
    }

    /// Runs `sql`, or shows why it's refused, in `editor`'s results view,
    /// focus staying in the editor.
    fn run_for_editor(
        &mut self,
        editor: &Entity<EditorView>,
        connection: Connection,
        sql: String,
        verdict: Verdict,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, path) = {
            let path = editor.read(cx).model().path().map(ToOwned::to_owned);
            (file_name(path.as_deref()).to_string(), path)
        };
        let source = Source::Editor(editor.entity_id());
        let pane = self.pane().clone();
        match verdict {
            Verdict::Refuse { index, message } => {
                let (_, view) = self.results_view(source, name, path, window, cx);
                view.update(cx, |view, cx| {
                    view.refuse(connection, sql, index, message, cx)
                });
            }
            verdict => {
                let confirmed = matches!(verdict, Verdict::Confirmed);
                self.show_results(source, name, path, connection, sql, confirmed, window, cx);
            }
        }
        // Focus stays in the editor.
        self.activate(pane, window, cx);
        window.focus(&editor.focus_handle(cx), cx);
    }

    /// `database.open_table`: every row of the table or view selected in
    /// the Databases panel, in a results view of its own, focused.
    pub(crate) fn open_database_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected_database_node(cx) else {
            return;
        };
        let Node::Table(at) = node else {
            let notice = Toast::info(tr!("workbench-sql-select-table"));
            self.toasts.update(cx, |layer, cx| layer.push(notice, cx));
            return;
        };
        let store = databases_store::store(cx);
        let Some(connection) = store.read(cx).connection(&at.connection).cloned() else {
            return;
        };
        let sql = select_all(&at.db, &at.table);
        let source = Source::Table {
            connection: at.connection.clone(),
            db: at.db.clone(),
            table: at.table.clone(),
        };
        let (pane, view) =
            self.show_results(source, at.table, None, connection, sql, false, window, cx);
        // Its pane active, so its commands (Cancel, Close Tab) find it.
        self.activate(pane, window, cx);
        window.focus(&view.focus_handle(cx), cx);
    }

    /// Runs `sql` against `connection` in `source`'s results view
    /// ([`Workbench::results_view`]): the pane it's in, and the view.
    #[allow(clippy::too_many_arguments)]
    fn show_results(
        &mut self,
        source: Source,
        name: String,
        path: Option<PathBuf>,
        connection: Connection,
        sql: String,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Pane>, Entity<QueryResultsView>) {
        let (pane, view) = self.results_view(source, name, path, window, cx);
        let database =
            databases_store::store(cx).update(cx, |store, cx| store.database(&connection.id, cx));
        let request = Request {
            connection,
            sql,
            database,
            confirmed,
        };
        view.update(cx, |view, cx| view.run(request, window, cx));
        (pane, view)
    }

    /// `source`'s results view: the one it has, shown where it is, or a new
    /// one below the active pane, split off if there's none.
    fn results_view(
        &mut self,
        source: Source,
        name: String,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Pane>, Entity<QueryResultsView>) {
        let shown = view_of(&source, cx).and_then(|view| {
            let pane = (self.panes(cx).into_iter()).find(|pane| {
                (pane.read(cx).tabs().iter()).any(|tab| tab.item().id() == ItemId(view.entity_id()))
            })?;
            Some((pane, view))
        });
        match shown {
            Some((pane, view)) => {
                let ix = (pane.read(cx).tabs().iter())
                    .position(|tab| tab.item().id() == ItemId(view.entity_id()));
                if let Some(ix) = ix {
                    pane.update(cx, |pane, cx| pane.activate(ix, window, cx));
                }
                (pane, view)
            }
            None => {
                let view = cx.new(|cx| QueryResultsView::new(source, name, path, window, cx));
                let active = self.pane().clone();
                let item = Box::new(view.clone());
                let pane = self.place_beside(&active, Direction::Down, item, window, cx);
                (pane, view)
            }
        }
    }

    /// Sets whether connection `id` is read-only. Making it writable waits
    /// for its running query; asking again meanwhile leaves it read-only.
    pub(crate) fn toggle_connection_read_only(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.sql.waiting.remove(id).is_some() {
            return;
        }
        let store = databases_store::store(cx);
        let Some(read_only) = store.read(cx).connection(id).map(|c| c.read_only) else {
            return;
        };
        if !read_only || !run_in_progress(id, cx) {
            store.update(cx, |store, cx| store.set_read_only(id, !read_only, cx));
            cx.notify();
            return;
        }
        let notice = Toast::info(tr!("workbench-sql-waiting"));
        self.toasts.update(cx, |layer, cx| layer.push(notice, cx));
        let waiting = id.to_owned();
        let task = cx.spawn(async move |workbench, cx| {
            loop {
                cx.background_executor().timer(WAIT).await;
                let done = workbench.update(cx, |workbench, cx| {
                    if run_in_progress(&waiting, cx) {
                        return false;
                    }
                    store.update(cx, |store, cx| store.set_read_only(&waiting, false, cx));
                    workbench.sql.waiting.remove(&waiting);
                    cx.notify();
                    true
                });
                if !matches!(done, Ok(false)) {
                    return;
                }
            }
        });
        self.sql.waiting.insert(id.to_owned(), task);
    }

    /// `sql.cancel`: stops the statement running in the active results
    /// view, or in the active editor's.
    pub(crate) fn cancel_sql(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.shown_results(cx) {
            view.update(cx, |view, cx| view.cancel(cx));
        }
    }
}

/// The connections offered for a SQL file, then Add SQLite Database….
pub(crate) struct ConnectionPicker {
    workbench: WeakEntity<Workbench>,
    editor: WeakEntity<EditorView>,
    connections: Vec<Connection>,
    /// The file's connection, marked.
    current: Option<String>,
    /// Indices into `connections`, `connections.len()` being Add.
    matches: Vec<usize>,
    /// What runs once one is chosen.
    then: Then,
}

impl ConnectionPicker {
    fn label(&self, ix: usize) -> SharedString {
        match self.connections.get(self.matches[ix]) {
            Some(connection) => connection.name.clone().into(),
            None => tr!("workbench-databases-add-sqlite"),
        }
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut App) {
        if let Some(editor) = self.editor.upgrade() {
            window.focus(&editor.focus_handle(cx), cx);
        }
    }
}

impl PickerDelegate for ConnectionPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        let query = query.to_lowercase();
        let add = tr!("workbench-databases-add-sqlite").to_lowercase();
        self.matches = (0..self.connections.len())
            .filter(|&ix| self.connections[ix].name.to_lowercase().contains(&query))
            .chain(add.contains(&query).then_some(self.connections.len()))
            .collect();
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        match self.connections.get(self.matches[ix]) {
            Some(connection) => connection.id.clone().into(),
            None => verbatim!("add").into(),
        }
    }

    /// The connection's name, marked if it's the file's, and its file; or
    /// Add SQLite Database….
    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let muted = fe_ui::ui_theme(cx).muted_text;
        let connection = self.connections.get(self.matches[ix]);
        let current = (connection.map(|c| &c.id))
            .filter(|id| self.current.as_ref() == Some(*id))
            .map(|_| {
                div()
                    .text_color(muted)
                    .child(tr!("workbench-setup-current"))
            });
        let detail = connection.map(|connection| match &connection.engine {
            Engine::Sqlite { path } => div()
                .text_color(muted)
                .child(path.to_string_lossy().into_owned()),
        });
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.label(ix))
            .children(current)
            .children(detail)
            .into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let current = (self.connections.get(self.matches[ix]))
            .filter(|c| self.current.as_ref() == Some(&c.id))
            .map(|_| tr!("workbench-setup-current"));
        joined_label([Some(self.label(ix)), current].into_iter().flatten())
    }

    /// Chooses the connection for the file, and runs if asked to; Add asks
    /// for a SQLite file, and chooses it once added.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        self.focus_editor(window, cx);
        let (Some(editor), Some(workbench)) = (self.editor.upgrade(), self.workbench.upgrade())
        else {
            return true;
        };
        let after = self.then.clone();
        let chosen = self.connections.get(self.matches[ix]).map(|c| c.id.clone());
        window.defer(cx, move |window, cx| {
            workbench.update(cx, |workbench, cx| {
                let then = move |workbench: &mut Workbench,
                                 id: &str,
                                 window: &mut Window,
                                 cx: &mut Context<Workbench>| {
                    workbench.set_sql_connection(&editor, id, cx);
                    match after {
                        Then::Nothing => {}
                        Then::AtCaret => {
                            window.focus(&editor.focus_handle(cx), cx);
                            workbench.run_sql(window, cx);
                        }
                        Then::Statement(sql) => {
                            window.focus(&editor.focus_handle(cx), cx);
                            workbench.run_statements(&editor, sql, window, cx);
                        }
                    }
                };
                match chosen.as_deref() {
                    Some(id) => then(workbench, id, window, cx),
                    None => workbench.add_sqlite_database_then(Some(Box::new(then)), window, cx),
                }
            })
        });
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.focus_editor(window, cx);
    }
}

#[cfg(test)]
impl Workbench {
    /// The connection picker in the modal layer, if it's the modal showing.
    pub(crate) fn connection_picker(&self, cx: &App) -> Option<Entity<Picker<ConnectionPicker>>> {
        let layer = self.shell().read(cx).modals().read(cx);
        layer.modal().filter(|id| *id == CONNECTION_PICKER)?;
        layer.modal_view()?.clone().downcast().ok()
    }

    /// The SQL status item's text, if it shows.
    pub(crate) fn sql_status(&self) -> Option<SharedString> {
        Some(self.sql.status.as_ref()?.0.clone())
    }
}

#[cfg(test)]
impl ConnectionPicker {
    /// The matches' labels.
    pub(crate) fn labels(&self) -> Vec<String> {
        (0..self.matches.len())
            .map(|ix| self.label(ix).to_string())
            .collect()
    }
}
