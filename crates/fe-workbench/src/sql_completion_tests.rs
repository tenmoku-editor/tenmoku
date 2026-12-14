//! Tables, views and columns in a `.sql` editor's completions, from its
//! connection's cached schema, through the editor's provider in a real
//! workbench over a temp dir. Fixture databases are made through `fe_db`,
//! and schema reads and runs, on fe-db's worker threads, are waited for in
//! real time.

use std::{cell::RefCell, future::Future, path::Path, pin::Pin, rc::Rc};

use fe_db::{Database, OpenOptions, RunEvent};
use fe_editor::completion::{CompletionItem, CompletionSession, CompletionTrigger};
use fe_gpui::EditorView;
use gpui::{Entity, Focusable as _, TestAppContext};

use crate::{
    databases_store::{self, SchemaState},
    tests::lsp::Lsp,
};

/// The fixture's schema: two tables sharing `id`, and a view.
const SHOP: &str = "
    CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER, total REAL, \"Order Note\" TEXT);
    CREATE VIEW active_users AS SELECT id, name FROM users;
";

/// Runs `sql` on a new SQLite file at `path` through fe-db; panics on an
/// error.
fn make_db(path: &Path, sql: &str) {
    std::fs::write(path, b"").unwrap();
    let db = Database::open_sqlite(path, OpenOptions { read_only: false }).unwrap();
    let run = db.run(sql.to_owned(), fe_db::Dialect::Sqlite);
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

/// A workbench whose store holds a connection to `shop.db` ([`SHOP`]), and
/// `q.sql` (`text`) open and focused, the caret at its end, bound to the
/// connection if `bound`: the connection's id and the editor.
fn opened(s: &mut Lsp, text: &str, bound: bool) -> (String, Entity<EditorView>) {
    // fe-db's worker threads wake the schema reads.
    s.cx.executor().allow_parking();
    let state = s.path(".state");
    s.cx.update(|_, cx| databases_store::set_state_dir(cx, Some(state)));
    let db = s.path("shop.db");
    make_db(&db, SHOP);
    let store = s.cx.update(|_, cx| databases_store::store(cx));
    let id = store.update(&mut s.cx, |store, cx| store.add_sqlite(db, cx));
    let file = s.path("q.sql");
    std::fs::write(&file, text).unwrap();
    if bound {
        let canonical = dunce::canonicalize(&file).unwrap();
        store.update(&mut s.cx, |store, cx| {
            store.set_file_connection(canonical, &id, cx)
        });
    }
    s.open("q.sql");
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("the file is shown");
    place_caret(s, &editor, text.len());
    (id, editor)
}

fn place_caret(s: &mut Lsp, editor: &Entity<EditorView>, caret: usize) {
    s.cx.update(|window, cx| {
        editor.update(cx, |view, cx| {
            view.model_mut().set_cursor(caret);
            cx.notify();
        });
        window.focus(&editor.focus_handle(cx), cx);
    });
    s.draw();
}

/// Replaces what `editor`'s buffer holds, the caret at its end.
fn set_text(s: &mut Lsp, editor: &Entity<EditorView>, text: &str) {
    editor.update(&mut s.cx, |view, cx| {
        view.model_mut().select_all();
        view.model_mut().insert(text);
        cx.notify();
    });
    place_caret(s, editor, text.len());
}

/// What `future` comes to, with the background work it waits on let run.
fn answer<T: 'static>(s: &mut Lsp, future: Pin<Box<dyn Future<Output = T>>>) -> T {
    let slot = Rc::new(RefCell::new(None));
    let filled = slot.clone();
    s.cx.update(|_, cx| {
        cx.spawn(async move |_| {
            let answer = future.await;
            *filled.borrow_mut() = Some(answer);
        })
        .detach();
    });
    s.until("the answer", |_| slot.borrow().is_some());
    slot.take().unwrap()
}

/// What `editor`'s provider offers at its caret, as a menu there would rank
/// it, and whether the list is incomplete.
fn asked(s: &mut Lsp, editor: &Entity<EditorView>) -> (Vec<CompletionItem>, bool) {
    let (snapshot, offset, reply) = s.cx.update(|_, cx| {
        let view = editor.read(cx);
        let provider = view.completion_provider().expect("a provider").clone();
        let snapshot = view.model().snapshot().clone();
        let offset = view.model().primary_selection().head();
        let reply = provider.completions(
            snapshot.id(),
            snapshot.version(),
            offset,
            CompletionTrigger::Invoked,
        );
        (snapshot, offset, reply)
    });
    let list = answer(s, reply).unwrap_or_default();
    let incomplete = list.is_incomplete;
    let session = CompletionSession::new(snapshot, offset, list);
    let items = (session.matches().iter())
        .map(|&ix| session.items()[ix].clone())
        .collect();
    (items, incomplete)
}

/// What's offered once connection `id`'s schema has been read: the first
/// ask reads it.
fn offered(s: &mut Lsp, id: &str, editor: &Entity<EditorView>) -> Vec<CompletionItem> {
    let store = s.cx.update(|_, cx| databases_store::store(cx));
    let read = |s: &mut Lsp| {
        store.read_with(&s.cx, |store, _| {
            matches!(store.schema_state(id), SchemaState::Read(_))
        })
    };
    if !read(s) {
        let (items, incomplete) = asked(s, editor);
        assert!(items.is_empty(), "{items:?}");
        assert!(incomplete, "asked again once read");
        s.until("the schema", read);
    }
    asked(s, editor).0
}

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|item| item.label.as_str()).collect()
}

fn sorted(items: &[CompletionItem]) -> Vec<&str> {
    let mut labels = labels(items);
    labels.sort_unstable();
    labels
}

fn item<'a>(items: &'a [CompletionItem], label: &str) -> &'a CompletionItem {
    (items.iter().find(|item| item.label == label)).unwrap_or_else(|| panic!("{label}: {items:?}"))
}

#[gpui::test]
fn from_offers_tables_and_views(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let (id, editor) = opened(&mut s, "SELECT * FROM ", true);
    let items = offered(&mut s, &id, &editor);
    assert_eq!(sorted(&items), ["active_users", "orders", "users"]);

    let users = item(&items, "users");
    assert_eq!(users.kind.as_deref(), Some("class"));
    assert_eq!(users.detail.as_deref(), Some("table · 2 columns"));
    let docs = users.documentation.as_deref().unwrap();
    assert!(docs.contains("id INTEGER PK\nname TEXT"), "{docs}");
    let at = "SELECT * FROM ".len();
    assert_eq!(users.edit, (at..at, "users".to_owned()));
    let view = item(&items, "active_users");
    assert_eq!(view.kind.as_deref(), Some("interface"));
    assert_eq!(view.detail.as_deref(), Some("view · 2 columns"));

    // The typed word is replaced, and `.` asks in a SQL editor.
    set_text(&mut s, &editor, "SELECT * FROM users u JOIN ord");
    let items = offered(&mut s, &id, &editor);
    assert_eq!(labels(&items)[0], "orders");
    let at = "SELECT * FROM users u JOIN ".len();
    assert_eq!(
        item(&items, "orders").edit,
        (at..at + 3, "orders".to_owned())
    );
    let triggers = s.cx.update(|_, cx| {
        let view = editor.read(cx);
        let provider = view.completion_provider().unwrap().clone();
        provider.trigger_characters(view.model().buffer().id())
    });
    assert!(triggers.contains(&".".to_owned()), "{triggers:?}");

    // Typing the schema qualifies every name.
    set_text(&mut s, &editor, "SELECT * FROM main.");
    let items = offered(&mut s, &id, &editor);
    let at = "SELECT * FROM ".len();
    assert_eq!(
        item(&items, "main.users").edit,
        (at..at + "main.".len(), "main.users".to_owned())
    );

    // Nothing in a comment, or where a new name goes.
    for text in ["SELECT * FROM -- ", "SELECT * FROM users "] {
        set_text(&mut s, &editor, text);
        assert_eq!(labels(&offered(&mut s, &id, &editor)), [] as [&str; 0]);
    }
}

#[gpui::test]
fn alias_dot_offers_that_tables_columns(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let text = "SELECT o.\nFROM users u JOIN orders o ON u.id = o.user_id";
    let (id, editor) = opened(&mut s, text, true);
    place_caret(&mut s, &editor, "SELECT o.".len());
    let items = offered(&mut s, &id, &editor);
    assert_eq!(sorted(&items), ["Order Note", "id", "total", "user_id"]);
    let id_item = item(&items, "id");
    assert_eq!(id_item.kind.as_deref(), Some("field"));
    assert_eq!(id_item.detail.as_deref(), Some("INTEGER PK"));
    // A name needing quotes is inserted quoted.
    let at = "SELECT o.".len();
    assert_eq!(
        item(&items, "Order Note").edit,
        (at..at, "\"Order Note\"".to_owned())
    );

    // By the table's name where it has no alias, or one not named yet.
    set_text(&mut s, &editor, "SELECT users.");
    assert_eq!(sorted(&offered(&mut s, &id, &editor)), ["id", "name"]);
}

#[gpui::test]
fn ambiguous_columns_are_qualified(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let text = "SELECT \nFROM users u JOIN orders o ON u.id = o.user_id";
    let (id, editor) = opened(&mut s, text, true);
    place_caret(&mut s, &editor, "SELECT ".len());
    let items = offered(&mut s, &id, &editor);
    // The columns, then the relations by their aliases.
    assert_eq!(
        labels(&items),
        [
            "Order Note",
            "name",
            "o.id",
            "total",
            "u.id",
            "user_id",
            "o",
            "u"
        ]
    );
    let at = "SELECT ".len();
    assert_eq!(item(&items, "u.id").edit, (at..at, "u.id".to_owned()));
    assert_eq!(item(&items, "o").label_detail.as_deref(), Some(" orders"));
    assert_eq!(
        item(&items, "o").detail.as_deref(),
        Some("table · 4 columns")
    );
}

#[gpui::test]
fn no_connection_no_items(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let (id, editor) = opened(&mut s, "SELECT * FROM ", false);
    let (items, incomplete) = asked(&mut s, &editor);
    assert!(items.is_empty(), "{items:?}");
    assert!(!incomplete);
    // Nothing was opened or read.
    let store = s.cx.update(|_, cx| databases_store::store(cx));
    let state = store.read_with(&s.cx, |store, _| store.schema_state(&id));
    assert_eq!(state, SchemaState::Unread);
    // And `.` isn't asked for in a file that isn't SQL.
    std::fs::write(s.path("notes.txt"), "a.").unwrap();
    s.open("notes.txt");
    let other = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .unwrap();
    let triggers = s.cx.update(|_, cx| {
        let view = other.read(cx);
        let provider = view.completion_provider().unwrap().clone();
        provider.trigger_characters(view.model().buffer().id())
    });
    assert!(!triggers.contains(&".".to_owned()), "{triggers:?}");
}

#[gpui::test]
fn a_new_table_is_offered_after_create(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let text = "CREATE TABLE t2(x);\nSELECT * FROM ";
    let (id, editor) = opened(&mut s, text, true);
    assert!(!labels(&offered(&mut s, &id, &editor)).contains(&"t2"));

    // Run the `CREATE`, as cmd-enter does.
    place_caret(&mut s, &editor, 3);
    let workbench = s.workbench.clone();
    s.cx.update(|window, cx| workbench.update(cx, |w, cx| w.run_sql(window, cx)));
    place_caret(&mut s, &editor, text.len());
    s.until("t2 offered", |s| {
        let editor = editor.clone();
        labels(&asked(s, &editor).0).contains(&"t2")
    });
}
