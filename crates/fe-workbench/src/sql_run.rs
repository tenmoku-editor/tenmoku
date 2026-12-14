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
//!   says so.
//! - **`sql.cancel`** stops the statement running in the active results
//!   view, or the active editor's.
//! - **`database.open_table`** runs `SELECT *` of the table or view
//!   selected in the Databases panel, in a view of its own: no buffer.

use std::{collections::HashMap, path::PathBuf};

use fe_db::Dialect;
use fe_gpui::EditorView;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, Focusable as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{ItemId, ModalId, StatusSide, picker::joined_label};

use crate::{
    Direction, Pane, Workbench,
    databases_panel::Node,
    databases_store::{self, Connection, Engine},
    pane::file_name,
    picker::{Picker, PickerDelegate},
    query_results_view::{QueryResultsView, Request, Source, view_of},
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
    status: Option<SharedString>,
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
            let sql = !remote && is_sql(editor.read(cx));
            if self.sql.flagged.insert(editor.entity_id(), sql) != Some(sql) {
                editor.update(cx, |editor, cx| editor.set_key_context_flag(FLAG, sql, cx));
            }
        }
        let status = match self.active_editor(cx).cloned() {
            Some(editor) if !remote && is_sql(editor.read(cx)) => {
                Some(match self.sql_connection(&editor, cx) {
                    Some(connection) => SharedString::from(connection.name),
                    None => tr!("workbench-sql-no-connection"),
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
                Some(text) => {
                    let tooltip = fe_command::l10n::command_label(CHOOSE, "");
                    let item = kiln_shell::StatusItem::new(
                        STATUS_ITEM,
                        StatusSide::Right,
                        STATUS_PRIORITY,
                        text,
                    )
                    .icon(fe_ui::Icon::Database)
                    .tooltip(tooltip)
                    .command(fe_command::Invocation::of(CHOOSE).expect("a valid command id"));
                    bar.set_item(item, cx);
                }
                None => bar.remove_item(STATUS_ITEM, cx),
            });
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
    fn sql_connection(&mut self, editor: &Entity<EditorView>, cx: &mut App) -> Option<Connection> {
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
    fn set_sql_connection(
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
        is_sql(editor.read(cx)).then_some(editor)
    }

    /// `sql.choose_connection`: the connection picker for the active SQL
    /// editor, which runs its statement once one is chosen if `then_run`.
    pub(crate) fn choose_sql_connection(
        &mut self,
        then_run: bool,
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
            then_run,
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
        let Some(connection) = self.sql_connection(&editor, cx) else {
            self.choose_sql_connection(true, window, cx);
            return;
        };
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
        let (name, path) = {
            let path = editor.read(cx).model().path().map(ToOwned::to_owned);
            (file_name(path.as_deref()).to_string(), path)
        };
        let source = Source::Editor(editor.entity_id());
        let pane = self.pane().clone();
        self.show_results(source, name, path, connection, sql, window, cx);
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
        let (pane, view) = self.show_results(source, at.table, None, connection, sql, window, cx);
        // Its pane active, so its commands (Cancel, Close Tab) find it.
        self.activate(pane, window, cx);
        window.focus(&view.focus_handle(cx), cx);
    }

    /// Runs `sql` against `connection` in `source`'s results view: the one
    /// it has, shown where it is, or a new one below the active pane, split
    /// off if there's none: the pane it's in, and the view.
    #[allow(clippy::too_many_arguments)]
    fn show_results(
        &mut self,
        source: Source,
        name: String,
        path: Option<PathBuf>,
        connection: Connection,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Pane>, Entity<QueryResultsView>) {
        let shown = view_of(&source, cx).and_then(|view| {
            let pane = (self.panes(cx).into_iter()).find(|pane| {
                (pane.read(cx).tabs().iter()).any(|tab| tab.item().id() == ItemId(view.entity_id()))
            })?;
            Some((pane, view))
        });
        let (pane, view) = match shown {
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
        };
        let database =
            databases_store::store(cx).update(cx, |store, cx| store.database(&connection.id, cx));
        let request = Request {
            connection,
            sql,
            database,
        };
        view.update(cx, |view, cx| view.run(request, cx));
        (pane, view)
    }

    /// `sql.cancel`: stops the statement running in the active results
    /// view, or in the active editor's.
    pub(crate) fn cancel_sql(&mut self, cx: &mut Context<Self>) {
        let active = (self.pane().read(cx).active_item())
            .and_then(|item| item.to_any_view().downcast::<QueryResultsView>().ok());
        let view = active.or_else(|| {
            let editor = self.active_editor(cx)?;
            view_of(&Source::Editor(editor.entity_id()), cx)
        });
        if let Some(view) = view {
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
    /// Runs the editor's statement once one is chosen.
    then_run: bool,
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
        let then_run = self.then_run;
        let chosen = self.connections.get(self.matches[ix]).map(|c| c.id.clone());
        window.defer(cx, move |window, cx| {
            workbench.update(cx, |workbench, cx| {
                let then = move |workbench: &mut Workbench,
                                 id: &str,
                                 window: &mut Window,
                                 cx: &mut Context<Workbench>| {
                    workbench.set_sql_connection(&editor, id, cx);
                    if then_run {
                        window.focus(&editor.focus_handle(cx), cx);
                        workbench.run_sql(window, cx);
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
        self.sql.status.clone()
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
