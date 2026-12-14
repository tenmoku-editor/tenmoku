//! The Databases panel (T2408): saved SQLite connections, each expanding
//! into its schema, kept in the state directory, and not offered in remote
//! windows. Fixture databases are made through `fe_db`, the open panel is
//! answered with `simulate_path_prompt_response`, and schemas, read on
//! fe-db's worker threads, are waited for in real time.

use std::path::{Path, PathBuf};

use fe_db::{Database, Dialect, OpenOptions, RunEvent};
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

use super::{draw, rail, run_command, toasts};
use crate::{
    DockPanel, Workbench,
    databases_panel::{DatabasesPanel, Kind, Node, Section, TableAt},
    databases_store::{self, DatabasesStore, SchemaState},
    terminal_panel::terminal_tabs_tests::until,
};

/// The fixture's schema: two tables, a view, an index and a trigger.
const SHOP: &str = "
    CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, active INTEGER DEFAULT 1);
    CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER, total REAL);
    CREATE UNIQUE INDEX users_name ON users (name, active);
    CREATE VIEW active_users AS SELECT id, name FROM users WHERE active;
    CREATE TRIGGER users_touch AFTER UPDATE ON users BEGIN SELECT 1; END;
";

/// Runs `sql` on the SQLite file at `path`, made empty first if it isn't
/// there, through fe-db; panics on an error.
pub(super) fn sql(path: &Path, sql: &str) {
    if !path.exists() {
        std::fs::write(path, b"").unwrap();
    }
    let db = Database::open_sqlite(path, OpenOptions { read_only: false }).unwrap();
    let run = db.run(sql.to_owned(), Dialect::Sqlite);
    futures::executor::block_on(async {
        loop {
            match run.events.recv().await.unwrap() {
                RunEvent::Error { error, .. } => panic!("{error}"),
                RunEvent::Finished => break,
                _ => {}
            }
        }
    });
}

/// A database `name` under `dir` with the [`SHOP`] schema.
fn shop(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    sql(&path, SHOP);
    path
}

/// A local workbench as [`super::remote_no_ai`]'s tests open one, its
/// editor focused, its databases kept under `state`.
fn opened<'a>(
    state: &Path,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workbench>,
    &'a mut VisualTestContext,
    tempfile::TempDir,
) {
    // fe-db's worker threads wake the schema reads.
    cx.executor().allow_parking();
    let (workbench, cx, dir) = super::remote_no_ai::opened(cx, false);
    let state = state.to_owned();
    cx.update(|_, cx| databases_store::set_state_dir(cx, Some(state)));
    (workbench, cx, dir)
}

/// Runs `database.add_sqlite`, the open panel answered with `path`.
fn add(path: &Path, cx: &mut VisualTestContext) {
    run_command("database.add_sqlite", cx);
    assert!(cx.did_prompt_for_paths(), "the open panel shows");
    let path = path.to_owned();
    cx.simulate_path_prompt_response(move |_| Some(vec![path]));
    draw(cx);
}

fn panel(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<DatabasesPanel> {
    workbench.read_with(cx, |workbench, cx| {
        workbench
            .dock()
            .read(cx)
            .databases()
            .cloned()
            .expect("the panel is made")
    })
}

fn store(cx: &mut VisualTestContext) -> Entity<DatabasesStore> {
    cx.update(|_, cx| databases_store::store(cx))
}

/// The ids of the store's connections, in order.
fn ids(cx: &mut VisualTestContext) -> Vec<String> {
    let store = store(cx);
    store.read_with(cx, |store, _| {
        (store.connections().iter()).map(|c| c.id.clone()).collect()
    })
}

/// Waits until connection `id`'s schema has been read.
fn read(id: &str, cx: &mut VisualTestContext) {
    let store = store(cx);
    until(cx, "the schema", |cx| {
        store.read_with(cx, |store, _| {
            matches!(store.schema_state(id), SchemaState::Read(_))
        })
    });
}

fn rows(panel: &Entity<DatabasesPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    panel.read_with(cx, |panel, cx| panel.rows(cx))
}

/// Expands each of `nodes`, in turn.
fn expand(panel: &Entity<DatabasesPanel>, nodes: &[Node], cx: &mut VisualTestContext) {
    panel.update(cx, |panel, cx| {
        for node in nodes {
            panel.set_expanded(node, true, cx);
        }
    });
    draw(cx);
}

/// Table or view `table` of connection `id`'s `main`.
fn at(id: &str, kind: Kind, table: &str) -> TableAt {
    TableAt {
        connection: id.to_owned(),
        db: "main".to_owned(),
        kind,
        table: table.to_owned(),
    }
}

fn select(panel: &Entity<DatabasesPanel>, node: Node, cx: &mut VisualTestContext) {
    panel.update(cx, |panel, cx| panel.select(&node, cx));
}

/// The connections the state file holds, as JSON.
fn saved(state: &Path) -> Vec<serde_json::Value> {
    let text = std::fs::read(DatabasesStore::file_in(state)).unwrap();
    serde_json::from_slice(&text).unwrap()
}

#[gpui::test]
fn adding_a_database_lists_its_schema(cx: &mut TestAppContext) {
    let (dbs, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let path = shop(dbs.path(), "shop.db");
    let (workbench, cx, _dir) = opened(state.path(), cx);
    add(&path, cx);
    let [id] = ids(cx).try_into().unwrap();
    read(&id, cx);
    let panel = panel(&workbench, cx);
    let shown = workbench.read_with(cx, |workbench, cx| {
        workbench.tool_shown(DockPanel::Databases.id(), cx)
    });
    assert!(shown, "the panel shows");
    // Added expanded and selected, its one database's groups straight under it.
    assert_eq!(rows(&panel, cx), ["shop", "  Tables", "  Views"]);
    assert_eq!(
        panel.read_with(cx, |panel, cx| panel.selected(cx)),
        Some(Node::Connection(id.clone()))
    );

    let users = at(&id, Kind::Tables, "users");
    let group = |kind| Node::Group {
        connection: id.clone(),
        db: "main".to_owned(),
        kind,
    };
    expand(
        &panel,
        &[
            group(Kind::Tables),
            group(Kind::Views),
            Node::Table(users.clone()),
            Node::Section(users.clone(), Section::Columns),
            Node::Section(users.clone(), Section::Indexes),
            Node::Section(users.clone(), Section::Triggers),
        ],
        cx,
    );
    assert_eq!(
        rows(&panel, cx),
        [
            "shop",
            "  Tables",
            "    orders  3 columns",
            "    users  3 columns",
            "      Columns",
            "        id  INTEGER PK",
            "        name  TEXT NOT NULL",
            "        active  INTEGER = 1",
            "      Indexes",
            "        users_name  (name, active) UNIQUE",
            "      Triggers",
            "        users_touch",
            "  Views",
            "    active_users  2 columns",
        ]
    );

    // A right click on a row, its detail drawn, selects it and opens the menu.
    let row = cx
        .debug_bounds("tree-detail:users")
        .expect("users' detail is drawn");
    cx.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    draw(cx);
    assert!(panel.read_with(cx, |panel, _| panel.menu_open()));
    assert_eq!(
        panel.read_with(cx, |panel, cx| panel.selected(cx)),
        Some(Node::Table(users))
    );
}

#[gpui::test]
fn connections_persist_and_reload(cx: &mut TestAppContext) {
    let (dbs, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (shop_db, crm_db) = (shop(dbs.path(), "shop.db"), shop(dbs.path(), "crm.sqlite"));
    let (workbench, cx, _dir) = opened(state.path(), cx);
    add(&shop_db, cx);
    add(&crm_db, cx);
    let [shop_id, crm_id] = ids(cx).try_into().unwrap();
    assert_eq!(shop_id.len(), databases_store::ID_LEN);
    assert_ne!(shop_id, crm_id);

    let panel = panel(&workbench, cx);
    select(&panel, Node::Connection(crm_id.clone()), cx);
    run_command("database.rename", cx);
    let input = panel
        .read_with(cx, |panel, _| panel.rename_input())
        .expect("the name field");
    assert_eq!(
        input.read_with(cx, |input, _| input.value().to_owned()),
        "crm"
    );
    input.update(cx, |input, cx| input.set_value("Customers", cx));
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(
        panel
            .read_with(cx, |panel, _| panel.rename_input())
            .is_none()
    );

    let reread = DatabasesStore::read(Some(DatabasesStore::file_in(state.path())));
    let now = store(cx).read_with(cx, |store, _| store.connections().to_vec());
    assert_eq!(reread.connections(), now);
    let names: Vec<_> = (now.iter())
        .map(|c| (c.name.as_str(), c.read_only, c.production))
        .collect();
    assert_eq!(names, [("shop", false, false), ("Customers", false, false)]);

    for connection in saved(state.path()) {
        let mut keys: Vec<_> = connection.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["engine", "id", "name", "production", "read_only"]);
        let engine = connection["engine"].as_object().unwrap();
        assert_eq!(engine.keys().collect::<Vec<_>>(), ["sqlite"]);
        let sqlite = engine["sqlite"].as_object().unwrap();
        assert_eq!(sqlite.keys().collect::<Vec<_>>(), ["path"]);
    }
}

#[gpui::test]
fn a_bad_file_is_refused(cx: &mut TestAppContext) {
    let (dbs, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let notes = dbs.path().join("notes.db");
    std::fs::write(&notes, "not a database\n").unwrap();
    let (workbench, cx, _dir) = opened(state.path(), cx);
    add(&notes, cx);
    assert_eq!(toasts(&workbench, cx), ["Not a SQLite database: notes.db"]);
    assert!(ids(cx).is_empty());
    assert!(
        !DatabasesStore::file_in(state.path()).exists(),
        "nothing written"
    );
}

#[gpui::test]
fn remove_closes_and_forgets(cx: &mut TestAppContext) {
    let (dbs, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (shop_db, crm_db) = (shop(dbs.path(), "shop.db"), shop(dbs.path(), "crm.db"));
    let (workbench, cx, _dir) = opened(state.path(), cx);
    add(&shop_db, cx);
    add(&crm_db, cx);
    let [shop_id, crm_id] = ids(cx).try_into().unwrap();
    read(&shop_id, cx);
    let panel = panel(&workbench, cx);
    // From a node under it.
    let users = at(&shop_id, Kind::Tables, "users");
    expand(
        &panel,
        &[Node::Group {
            connection: shop_id.clone(),
            db: "main".to_owned(),
            kind: Kind::Tables,
        }],
        cx,
    );
    select(&panel, Node::Table(users), cx);
    run_command("database.remove", cx);

    assert!(shop_db.exists(), "the file stays");
    assert_eq!(ids(cx), std::slice::from_ref(&crm_id));
    let saved: Vec<_> = (saved(state.path()).iter())
        .map(|connection| connection["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(saved, [crm_id]);
    let store = store(cx);
    store.read_with(cx, |store, _| {
        assert_eq!(store.schema_state(&shop_id), SchemaState::Unread);
        assert!(store.schema(&shop_id).is_none(), "closed");
    });
    assert!(rows(&panel, cx).iter().all(|row| !row.contains("shop")));
}

#[gpui::test]
fn refresh_shows_new_tables(cx: &mut TestAppContext) {
    let (dbs, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let path = shop(dbs.path(), "shop.db");
    let (workbench, cx, _dir) = opened(state.path(), cx);
    add(&path, cx);
    let [id] = ids(cx).try_into().unwrap();
    read(&id, cx);
    let panel = panel(&workbench, cx);
    let tables = Node::Group {
        connection: id.clone(),
        db: "main".to_owned(),
        kind: Kind::Tables,
    };
    expand(&panel, std::slice::from_ref(&tables), cx);
    assert!(!rows(&panel, cx).iter().any(|row| row.contains("invoices")));

    sql(
        &path,
        "CREATE TABLE invoices (id INTEGER PRIMARY KEY, due TEXT);",
    );
    select(&panel, tables, cx);
    run_command("database.refresh", cx);
    read(&id, cx);
    draw(cx);
    let rows = rows(&panel, cx);
    assert!(
        rows.contains(&"    invoices  2 columns".to_owned()),
        "{rows:#?}"
    );
}

#[gpui::test]
fn remote_windows_offer_no_databases(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = super::remote_no_ai::opened(cx, true);
    let rail = rail(&workbench, cx);
    assert!(!rail.contains(&DockPanel::Databases.id()), "{rail:?}");
    run_command("database.show", cx);
    assert_eq!(
        toasts(&workbench, cx),
        ["Databases aren't available in remote windows yet"]
    );
    let made = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).databases().is_some()
    });
    assert!(!made, "no panel");
    let rail = super::rail(&workbench, cx);
    assert!(!rail.contains(&DockPanel::Databases.id()), "{rail:?}");
}
