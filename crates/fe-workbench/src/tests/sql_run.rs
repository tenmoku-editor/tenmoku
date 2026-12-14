//! Run SQL (T2410): a `.sql` editor's statement at the caret, or its
//! selection's statements, run against the file's connection, with the
//! results below. Fixture databases are made through `fe_db`, and runs, on
//! fe-db's worker threads, are waited for in real time.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use fe_buffer::Buffer;
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorSettings, EditorTheme, EditorView, commands::RunCommand};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{databases_panel::sql, draw, remote_no_ai::palette_ids, run_command, toasts};
use crate::{
    Direction, Launch, Workbench,
    databases_panel::{Kind, Node, TableAt},
    databases_store::{self, SchemaState},
    query_results_view::{QueryResultsView, Source, view_of},
    terminal_panel::terminal_tabs_tests::until,
};

/// The fixture's table: three users.
pub(super) const USERS: &str = "
    CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
    INSERT INTO users (name) VALUES ('ada'), ('bo'), ('cy');
";

/// A window on a folder holding `q.sql` (`text`) and `shop.db` ([`USERS`]),
/// `q.sql` focused, the database saved as a connection.
pub(super) struct Fixture {
    pub(super) workbench: Entity<Workbench>,
    pub(super) editor: Entity<EditorView>,
    /// The connection's id.
    pub(super) id: String,
    pub(super) root: PathBuf,
    pub(super) _dir: tempfile::TempDir,
    pub(super) state: tempfile::TempDir,
}

/// Opens a [`Fixture`], in a remote window if `remote`.
pub(super) fn opened<'a>(
    text: &str,
    remote: bool,
    cx: &'a mut TestAppContext,
) -> (Fixture, &'a mut VisualTestContext) {
    // fe-db's worker threads wake the runs.
    cx.executor().allow_parking();
    let state = tempfile::tempdir().unwrap();
    let (workbench, cx, dir) = super::remote_no_ai::opened(cx, remote);
    let dir_state = state.path().to_owned();
    cx.update(|_, cx| databases_store::set_state_dir(cx, Some(dir_state)));
    let root = dunce::canonicalize(dir.path()).unwrap();
    let db = root.join("shop.db");
    sql(&db, USERS);
    let store = cx.update(|_, cx| databases_store::store(cx));
    let id = store.update(cx, |store, cx| store.add_sqlite(db, cx));
    let editor = open_sql(&workbench, &root.join("q.sql"), text, cx);
    let fixture = Fixture {
        workbench,
        editor,
        id,
        root,
        _dir: dir,
        state,
    };
    (fixture, cx)
}

/// Writes `text` to `path`, opens it in the active pane, and focuses it.
pub(super) fn open_sql(
    workbench: &Entity<Workbench>,
    path: &Path,
    text: &str,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    std::fs::write(path, text).unwrap();
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let opened = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(opened, window, cx)));
    let mut editor = None;
    until(cx, "the file opens", |cx| {
        editor = workbench.read_with(cx, |workbench, cx| {
            let editor = workbench.active_editor(cx)?;
            (editor.read(cx).model().path() == Some(path)).then(|| editor.clone())
        });
        editor.is_some()
    });
    let editor = editor.unwrap();
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
    editor
}

/// Chooses the fixture's connection for `q.sql`, as the picker would.
pub(super) fn choose(f: &Fixture, cx: &mut VisualTestContext) {
    choose_for(&f.root.join("q.sql"), &f.id, cx);
}

/// Chooses connection `id` for the file at `path`, as the picker would.
pub(super) fn choose_for(path: &Path, id: &str, cx: &mut VisualTestContext) {
    let store = cx.update(|_, cx| databases_store::store(cx));
    let path = path.to_owned();
    store.update(cx, |store, cx| store.set_file_connection(path, id, cx));
    draw(cx);
}

/// Runs `id` as a key in the SQL editor would.
pub(super) fn dispatch(id: &str, cx: &mut VisualTestContext) {
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("editor").flag("sql"));
    let run = RunCommand(Invocation::of(id).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Puts the caret, or selects, `range` of the editor's text.
pub(super) fn select(
    editor: &Entity<EditorView>,
    range: std::ops::Range<usize>,
    cx: &mut VisualTestContext,
) {
    editor.update(cx, |editor, cx| editor.select_and_reveal(range, cx));
    draw(cx);
}

/// `source`'s results view, once it shows.
pub(super) fn results(source: &Source, cx: &mut VisualTestContext) -> Entity<QueryResultsView> {
    let mut view = None;
    until(cx, "the results view", |cx| {
        view = cx.update(|_, cx| view_of(source, cx));
        view.is_some()
    });
    view.unwrap()
}

/// The editor's results view, once its run is no longer running.
pub(super) fn settled(
    editor: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> Entity<QueryResultsView> {
    let view = results(&Source::Editor(editor.entity_id()), cx);
    until(cx, "the run", |cx| {
        view.read_with(cx, |view, _| !view.is_running())
    });
    view
}

pub(super) fn state(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.state_text().to_string())
}

fn rows(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) -> Vec<Vec<String>> {
    view.read_with(cx, |view, cx| view.shown_rows(cx))
}

fn title(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) -> String {
    use kiln_shell::PaneItem as _;
    view.read_with(cx, |view, cx| view.tab_title(cx).to_string())
}

const TWO: &str = "SELECT 1 AS a;\nSELECT name FROM users;";

#[gpui::test]
fn cmd_enter_runs_the_statement_at_the_caret(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, false, cx);
    choose(&f, cx);
    // On line 2.
    select(&f.editor, 20..20, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.column_names(), ["name"]);
        assert_eq!(view.first_line(), "SELECT name FROM users;");
    });
    assert_eq!(rows(&view, cx), [["ada"], ["bo"], ["cy"]]);
    assert!(
        state(&view, cx).starts_with("3 rows · "),
        "{}",
        state(&view, cx)
    );
    assert_eq!(title(&view, cx), "Results: q.sql");

    // In the pane below the editor's, which keeps focus.
    let below = f.workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().clone();
        let below = (workbench.pane_group(cx)).neighbour(&pane, Direction::Down, cx);
        below.is_some_and(|below| {
            (below.read(cx).tabs().iter())
                .any(|tab| tab.item().id() == kiln_shell::ItemId(view.entity_id()))
        })
    });
    assert!(below, "the results are below");
    let focused = cx.update(|window, cx| f.editor.focus_handle(cx).is_focused(window));
    assert!(focused, "the editor keeps focus");

    // A rerun reuses the view.
    select(&f.editor, 3..3, cx);
    dispatch("sql.run", cx);
    let again = settled(&f.editor, cx);
    assert_eq!(again, view);
    assert_eq!(rows(&view, cx), [["1"]]);
}

#[gpui::test]
fn a_selection_runs_its_statements(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, false, cx);
    choose(&f, cx);
    select(&f.editor, 0..TWO.len(), cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    let segments = view.read_with(cx, |view, _| view.segments());
    assert_eq!(segments, ["1: SELECT … a", "2: SELECT … users"]);
    assert_eq!(rows(&view, cx), [["1"]]);
    view.update(cx, |view, cx| view.show(1, cx));
    assert_eq!(rows(&view, cx), [["ada"], ["bo"], ["cy"]]);
}

#[gpui::test]
fn the_first_run_asks_for_a_connection_and_remembers_it(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, false, cx);
    let status = |cx: &mut VisualTestContext| {
        f.workbench.read_with(cx, |workbench, _| {
            workbench.sql_status().map(|s| s.to_string())
        })
    };
    assert_eq!(status(cx).as_deref(), Some("No Connection"));
    select(&f.editor, 20..20, cx);
    dispatch("sql.run", cx);
    let picker = f
        .workbench
        .read_with(cx, |workbench, cx| workbench.connection_picker(cx))
        .expect("the picker shows");
    let labels = picker.read_with(cx, |picker, _| picker.delegate.labels());
    assert_eq!(labels, ["shop", "Add SQLite Database…"]);
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(status(cx).as_deref(), Some("shop"));
    // And then it ran.
    let view = settled(&f.editor, cx);
    assert_eq!(rows(&view, cx), [["ada"], ["bo"], ["cy"]]);
    let saved = std::fs::read_to_string(f.state.path().join("databases/files.json")).unwrap();
    assert!(saved.contains("q.sql"), "{saved}");

    // A new window, as after a restart, runs it without asking.
    cx.update(|_, cx| databases_store::forget_store(cx));
    let path = f.root.join("q.sql");
    let launch = Launch {
        root: Some(f.root.clone()),
        file: Some((path, Some(Buffer::new(TWO).into()))),
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let hosts = crate::local_hosts();
        let settings = EditorSettings::default();
        Workbench::with_location(launch, None, hosts, theme, settings, window, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        let editor = workbench.read(cx).active_editor(cx).cloned().unwrap();
        window.focus(&editor.focus_handle(cx), cx);
    });
    draw(cx);
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    let editor = editor.unwrap();
    select(&editor, 20..20, cx);
    dispatch("sql.run", cx);
    let asked = workbench.read_with(cx, |workbench, cx| workbench.connection_picker(cx));
    assert!(asked.is_none(), "no picker");
    let view = settled(&editor, cx);
    assert_eq!(rows(&view, cx), [["ada"], ["bo"], ["cy"]]);
}

#[gpui::test]
fn no_statement_at_the_cursor(cx: &mut TestAppContext) {
    let text = "SELECT 1;\n\nSELECT 2;";
    let (f, cx) = opened(text, false, cx);
    choose(&f, cx);
    select(&f.editor, 10..10, cx);
    dispatch("sql.run", cx);
    assert_eq!(toasts(&f.workbench, cx), ["No statement at the cursor"]);
    let shown = cx.update(|_, cx| view_of(&Source::Editor(f.editor.entity_id()), cx));
    assert!(shown.is_none(), "nothing ran");
}

#[gpui::test]
fn cancel_interrupts_a_long_query(cx: &mut TestAppContext) {
    let text = "SELECT 1 AS a;\n\
        WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c;";
    let (f, cx) = opened(text, false, cx);
    choose(&f, cx);
    select(&f.editor, 20..20, cx);
    dispatch("sql.run", cx);
    let view = results(&Source::Editor(f.editor.entity_id()), cx);
    std::thread::sleep(Duration::from_millis(100));
    draw(cx);
    assert!(
        state(&view, cx).starts_with("Running…"),
        "{}",
        state(&view, cx)
    );
    let cancelled = Instant::now();
    dispatch("sql.cancel", cx);
    until(cx, "Cancelled", |cx| state(&view, cx) == "Cancelled");
    assert!(cancelled.elapsed() < Duration::from_secs(1));

    // The next run works.
    select(&f.editor, 3..3, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    assert_eq!(rows(&view, cx), [["1"]]);
}

#[gpui::test]
fn errors_show_in_the_results(cx: &mut TestAppContext) {
    let (f, cx) = opened("SELECT * FROM nope", false, cx);
    choose(&f, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    assert_eq!(state(&view, cx), "no such table: nope");
    assert!(
        view.read_with(cx, |view, _| view.failed()),
        "on the error tint"
    );
}

#[gpui::test]
fn create_table_refreshes_the_explorer(cx: &mut TestAppContext) {
    let (f, cx) = opened("CREATE TABLE invoices (id INTEGER, due TEXT);", false, cx);
    choose(&f, cx);
    run_command("database.show", cx);
    let panel = f.workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).databases().cloned().unwrap()
    });
    let tables = Node::Group {
        connection: f.id.clone(),
        db: "main".to_owned(),
        kind: Kind::Tables,
    };
    panel.update(cx, |panel, cx| {
        panel.set_expanded(&Node::Connection(f.id.clone()), true, cx);
    });
    let store = cx.update(|_, cx| databases_store::store(cx));
    let read = |cx: &mut VisualTestContext| {
        store.read_with(cx, |store, _| {
            matches!(store.schema_state(&f.id), SchemaState::Read(_))
        })
    };
    until(cx, "the schema", read);
    panel.update(cx, |panel, cx| panel.set_expanded(&tables, true, cx));
    draw(cx);

    let editor = f.editor.clone();
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    assert_eq!(state(&view, cx), "0 rows changed");
    until(cx, "invoices in the panel", |cx| {
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        rows.contains(&"    invoices  2 columns".to_owned())
    });
}

#[gpui::test]
fn open_table_from_the_panel(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, false, cx);
    run_command("database.show", cx);
    let panel = f.workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).databases().cloned().unwrap()
    });
    let store = cx.update(|_, cx| databases_store::store(cx));
    panel.update(cx, |panel, cx| {
        panel.set_expanded(&Node::Connection(f.id.clone()), true, cx);
    });
    until(cx, "the schema", |cx| {
        store.read_with(cx, |store, _| {
            matches!(store.schema_state(&f.id), SchemaState::Read(_))
        })
    });
    let users = Node::Table(TableAt {
        connection: f.id.clone(),
        db: "main".to_owned(),
        kind: Kind::Tables,
        table: "users".to_owned(),
    });
    panel.update(cx, |panel, cx| {
        panel.set_expanded(
            &Node::Group {
                connection: f.id.clone(),
                db: "main".to_owned(),
                kind: Kind::Tables,
            },
            true,
            cx,
        );
        panel.select(&users, cx);
    });
    cx.update(|window, cx| window.focus(&panel.focus_handle(cx), cx));
    draw(cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    let source = Source::Table {
        connection: f.id.clone(),
        db: "main".to_owned(),
        table: "users".to_owned(),
    };
    let view = results(&source, cx);
    until(cx, "the rows", |cx| {
        !view.read_with(cx, |view, _| view.is_running())
    });
    assert_eq!(title(&view, cx), "Results: users");
    assert_eq!(rows(&view, cx), [["1", "ada"], ["2", "bo"], ["3", "cy"]]);
    // No buffer was made.
    let editors = f
        .workbench
        .read_with(cx, |workbench, cx| workbench.open_editors(cx).len());
    assert_eq!(editors, 2, "a.rs and q.sql");
}

#[gpui::test]
fn not_offered_in_remote_windows(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, true, cx);
    // Its keys are the editor's own there.
    assert!(!flagged(cx), "no sql flag");
    let ids = palette_ids(&f.workbench, cx);
    assert!(!ids.iter().any(|id| id.starts_with("sql.")), "{ids:?}");
}

/// Whether the focused editor has the `sql` flag in its key context.
fn flagged(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| (window.context_stack().iter()).any(|context| context.contains("sql")))
}

#[gpui::test]
fn a_local_windows_palette_offers_running_sql(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, false, cx);
    assert!(flagged(cx), "the sql flag");
    let ids = palette_ids(&f.workbench, cx);
    for id in ["sql.run", "sql.choose_connection", "sql.cancel"] {
        assert!(ids.iter().any(|listed| listed == id), "{id}: {ids:?}");
    }
}

/// The Databases panel, shown, with connection `id` and its tables
/// expanded once its schema has been read.
fn expanded_panel(
    f: &Fixture,
    cx: &mut VisualTestContext,
) -> Entity<crate::databases_panel::DatabasesPanel> {
    run_command("database.show", cx);
    let panel = f.workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).databases().cloned().unwrap()
    });
    panel.update(cx, |panel, cx| {
        panel.set_expanded(&Node::Connection(f.id.clone()), true, cx);
    });
    let store = cx.update(|_, cx| databases_store::store(cx));
    until(cx, "the schema", |cx| {
        store.read_with(cx, |store, _| {
            matches!(store.schema_state(&f.id), SchemaState::Read(_))
        })
    });
    let tables = Node::Group {
        connection: f.id.clone(),
        db: "main".to_owned(),
        kind: Kind::Tables,
    };
    panel.update(cx, |panel, cx| panel.set_expanded(&tables, true, cx));
    draw(cx);
    panel
}

/// Rows of `x` from 1 up: as many as asked for, past the first page.
const MANY: &str = "SELECT x FROM (WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c LIMIT 2000) SELECT x FROM c);";

#[gpui::test]
fn schema_changes_show_while_rows_are_held(cx: &mut TestAppContext) {
    let text = format!("CREATE TABLE invoices (id INTEGER);\n{MANY}");
    let (f, cx) = opened(&text, false, cx);
    choose(&f, cx);
    let panel = expanded_panel(&f, cx);
    let editor = f.editor.clone();
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    select(&f.editor, 0..text.len(), cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    // The last statement holds its cursor, for more rows ...
    assert_eq!(state(&view, cx), "500 rows · more");
    // ... and the panel has the new table all the same.
    until(cx, "invoices in the panel", |cx| {
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        rows.contains(&"    invoices  1 column".to_owned())
    });
    // A refresh while the cursor is held reads the schema too.
    sql(&f.root.join("shop.db"), "CREATE TABLE notes (body TEXT);");
    panel.update(cx, |panel, cx| {
        panel.select(&Node::Connection(f.id.clone()), cx)
    });
    run_command("database.refresh", cx);
    until(cx, "notes in the panel", |cx| {
        let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
        rows.contains(&"    notes  1 column".to_owned())
    });
    assert_eq!(state(&view, cx), "500 rows · more");
}

#[gpui::test]
fn cancelling_an_older_view_leaves_a_newer_run(cx: &mut TestAppContext) {
    let long =
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c;";
    let (f, cx) = opened(long, false, cx);
    choose(&f, cx);
    dispatch("sql.run", cx);
    let older = results(&Source::Editor(f.editor.entity_id()), cx);
    let r = open_sql(&f.workbench, &f.root.join("r.sql"), long, cx);
    choose_for(&f.root.join("r.sql"), &f.id, cx);
    // r.sql's run starts, ending q.sql's, and q.sql's view is cancelled
    // before it has heard so.
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("editor").flag("sql"));
    let run = RunCommand(Invocation::of("sql.run").unwrap().context(context));
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(run), cx);
        older.update(cx, |view, cx| view.cancel(cx));
    });
    let newer = results(&Source::Editor(r.entity_id()), cx);
    until(cx, "q.sql's view ends", |cx| {
        state(&older, cx) == "Cancelled"
    });
    std::thread::sleep(Duration::from_millis(200));
    draw(cx);
    assert!(
        state(&newer, cx).starts_with("Running…"),
        "{}",
        state(&newer, cx)
    );
    newer.update(cx, |view, cx| view.cancel(cx));
    until(cx, "r.sql's view ends", |cx| {
        state(&newer, cx) == "Cancelled"
    });
}

#[gpui::test]
fn open_table_activates_its_pane(cx: &mut TestAppContext) {
    let (f, cx) = opened(TWO, false, cx);
    sql(&f.root.join("shop.db"), "CREATE TABLE orders (id INTEGER);");
    let panel = expanded_panel(&f, cx);
    let table = |name: &str| {
        Node::Table(TableAt {
            connection: f.id.clone(),
            db: "main".to_owned(),
            kind: Kind::Tables,
            table: name.to_owned(),
        })
    };
    let active = |cx: &mut VisualTestContext| {
        f.workbench
            .read_with(cx, |workbench, _| workbench.pane().clone())
    };
    let editor_pane = active(cx);
    let back_to_the_editor = |cx: &mut VisualTestContext| {
        let pane = editor_pane.clone();
        cx.update(|window, cx| {
            f.workbench
                .update(cx, |workbench, cx| workbench.activate(pane, window, cx))
        });
        draw(cx);
    };
    let open = |name: &str, cx: &mut VisualTestContext| {
        panel.update(cx, |panel, cx| panel.select(&table(name), cx));
        run_command("database.open_table", cx);
    };
    // The first opens a pane below, active.
    open("users", cx);
    let below = active(cx);
    assert_ne!(below, editor_pane, "the pane below is active");
    // A pane already below takes another table's view, and is active.
    back_to_the_editor(cx);
    open("orders", cx);
    assert_eq!(active(cx), below);
    // A view shown again where it is: its pane is active.
    back_to_the_editor(cx);
    open("users", cx);
    assert_eq!(active(cx), below);
    let shown = below.read_with(cx, |pane, cx| {
        let ix = pane.active()?;
        Some(pane.tabs()[ix].item().tab_title(cx).to_string())
    });
    assert_eq!(shown.as_deref(), Some("Results: users"));
}
