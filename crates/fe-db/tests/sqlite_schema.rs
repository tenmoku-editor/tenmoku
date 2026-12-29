//! A SQLite connection's schema.

mod support;

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use fe_db::{ColumnInfo, Database, DbError, Dialect, Index, RunEvent, Schema, SchemaDb, Table};
use support::{file as fixture, rows};

fn open(path: &Path) -> Database {
    support::open(path, true)
}

fn schema(db: &Database) -> Schema {
    futures::executor::block_on(db.schema()).unwrap()
}

/// Runs `sql`, which returns no rows, failing on an error.
fn run(db: &Database, sql: &str) {
    assert_eq!(rows(db, sql), Vec::<fe_db::Row>::new());
}

fn column(name: &str, decl_type: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        decl_type: decl_type.to_owned(),
        ..ColumnInfo::default()
    }
}

/// An SQL string literal of `path`.
fn literal(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', "''"))
}

#[test]
fn lists_tables_views_columns_indexes_triggers() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(
        dir.path(),
        "shop.db",
        "CREATE TABLE orders (
             customer INTEGER NOT NULL,
             line INTEGER,
             status TEXT NOT NULL DEFAULT 'open',
             note,
             PRIMARY KEY (customer, line)
         );
         CREATE UNIQUE INDEX orders_note ON orders (note, status);
         CREATE VIEW open_orders AS SELECT customer, line FROM orders WHERE status = 'open';
         CREATE TRIGGER orders_touch AFTER UPDATE ON orders BEGIN SELECT 1; END;",
    );
    let db = open(&path);
    assert_eq!(
        schema(&db),
        Schema {
            databases: vec![SchemaDb {
                name: "main".to_owned(),
                tables: vec![Table {
                    name: "orders".to_owned(),
                    columns: vec![
                        ColumnInfo {
                            not_null: true,
                            primary_key: 1,
                            ..column("customer", "INTEGER")
                        },
                        ColumnInfo {
                            primary_key: 2,
                            ..column("line", "INTEGER")
                        },
                        ColumnInfo {
                            not_null: true,
                            default: Some("'open'".to_owned()),
                            ..column("status", "TEXT")
                        },
                        column("note", ""),
                    ],
                    indexes: vec![Index {
                        name: "orders_note".to_owned(),
                        unique: true,
                        columns: vec!["note".to_owned(), "status".to_owned()],
                    }],
                    triggers: vec!["orders_touch".to_owned()],
                }],
                views: vec![Table {
                    name: "open_orders".to_owned(),
                    columns: vec![column("customer", "INTEGER"), column("line", "INTEGER")],
                    indexes: vec![],
                    triggers: vec![],
                }],
            }],
        }
    );
}

#[test]
fn attached_databases_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let main = fixture(dir.path(), "main.db", "CREATE TABLE a (x);");
    let other = fixture(dir.path(), "other.db", "CREATE TABLE b (y);");
    let db = open(&main);
    run(
        &db,
        &format!("ATTACH DATABASE {} AS other", literal(&other)),
    );

    let schema = schema(&db);
    let names: Vec<&str> = schema.databases.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["main", "other"]);
    let tables = |i: usize| -> Vec<&str> {
        schema.databases[i]
            .tables
            .iter()
            .map(|t| t.name.as_str())
            .collect()
    };
    assert_eq!(tables(0), ["a"]);
    assert_eq!(tables(1), ["b"]);
}

#[test]
fn quoted_identifiers() {
    let dir = tempfile::tempdir().unwrap();
    let main = fixture(
        dir.path(),
        "main.db",
        r#"CREATE TABLE "odd ""name""; drop" ("a b" INTEGER, "c""d" TEXT);
           CREATE INDEX "i""x" ON "odd ""name""; drop" ("c""d");"#,
    );
    let other = fixture(dir.path(), "other.db", "CREATE TABLE b (y);");
    let db = open(&main);
    run(
        &db,
        &format!(r#"ATTACH DATABASE {} AS "we""ird""#, literal(&other)),
    );

    let schema = schema(&db);
    assert_eq!(
        schema.databases[0].tables,
        [Table {
            name: r#"odd "name"; drop"#.to_owned(),
            columns: vec![column("a b", "INTEGER"), column(r#"c"d"#, "TEXT")],
            indexes: vec![Index {
                name: r#"i"x"#.to_owned(),
                unique: false,
                columns: vec![r#"c"d"#.to_owned()],
            }],
            triggers: vec![],
        }]
    );
    assert_eq!(schema.databases[1].name, r#"we"ird"#);
    assert_eq!(schema.databases[1].tables[0].name, "b");
}

/// Tables named like SQLite's table-valued pragma functions don't stand in
/// for them: the schema is read with PRAGMA statements.
#[test]
fn tables_named_like_pragmas_dont_shadow_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(
        dir.path(),
        "shadow.db",
        "CREATE TABLE pragma_database_list (name, seq);
         CREATE TABLE pragma_table_xinfo (a);
         CREATE TABLE pragma_index_list (a);
         CREATE TABLE pragma_index_xinfo (a);
         CREATE TABLE t (b INTEGER);
         CREATE INDEX t_b ON t (b);",
    );
    let db = open(&path);
    let schema = schema(&db);
    let names: Vec<&str> = schema.databases.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["main"]);
    let main = &schema.databases[0];
    let tables: Vec<&str> = main.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        tables,
        [
            "pragma_database_list",
            "pragma_index_list",
            "pragma_index_xinfo",
            "pragma_table_xinfo",
            "t"
        ]
    );
    assert_eq!(
        main.tables[4],
        Table {
            name: "t".to_owned(),
            columns: vec![column("b", "INTEGER")],
            indexes: vec![Index {
                name: "t_b".to_owned(),
                unique: false,
                columns: vec!["b".to_owned()],
            }],
            triggers: vec![],
        }
    );
}

/// A trigger is on its table whatever the case it names it in, and a TEMP
/// trigger is on the table it names in another database: by its `ON`
/// clause's database, or else as SQLite finds the name.
#[test]
fn triggers_find_their_tables_as_sqlite_does() {
    let dir = tempfile::tempdir().unwrap();
    let main = fixture(
        dir.path(),
        "main.db",
        "CREATE TABLE Foo (a);
         CREATE TABLE items (x);
         CREATE VIEW Vw AS SELECT 1 AS x;
         CREATE TRIGGER tr AFTER INSERT ON fOO BEGIN SELECT 1; END;
         CREATE TRIGGER tv INSTEAD OF INSERT ON vW BEGIN SELECT 1; END;",
    );
    let other = fixture(dir.path(), "other.db", "CREATE TABLE Items (y);");
    let db = support::open(&main, false);
    run(
        &db,
        &format!(
            "ATTACH DATABASE {} AS aux;
             CREATE TEMP TRIGGER t1 AFTER INSERT ON aux.ITEMS BEGIN SELECT 1; END;
             CREATE TEMP TRIGGER t2 AFTER DELETE ON foo BEGIN SELECT 1; END;",
            literal(&other)
        ),
    );

    let schema = schema(&db);
    let triggers = |db: &str, table: &str| -> Vec<String> {
        let db = schema.databases.iter().find(|d| d.name == db).unwrap();
        let table = db.tables.iter().chain(&db.views).find(|t| t.name == table);
        table.unwrap().triggers.clone()
    };
    assert_eq!(triggers("main", "Foo"), ["t2", "tr"]);
    assert_eq!(triggers("main", "Vw"), ["tv"]);
    assert_eq!(triggers("main", "items"), Vec::<String>::new());
    assert_eq!(triggers("aux", "Items"), ["t1"]);
}

/// Interrupting, or starting a run, once the last run is over doesn't stop
/// a schema read: `sqlite3_interrupt` would stop whatever is executing. A
/// run queued behind the read is still cancelled by the interrupts.
#[test]
fn interrupts_leave_a_schema_read_alone() {
    let tables: String = (0..300)
        .map(|i| format!("CREATE TABLE t{i} (a, b, c); CREATE INDEX i{i} ON t{i} (a);"))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "many.db", &tables);
    let db = open(&path);
    rows(&db, "SELECT 1");

    let reading = AtomicBool::new(true);
    let (schema, later) = thread::scope(|s| {
        // Hold the schema read until the queued run is cancelled. The
        // worker can otherwise finish both before the new thread starts.
        let lock = rusqlite::Connection::open(&path).unwrap();
        lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let schema = db.schema();
        let later = db.run("SELECT 2".to_owned(), Dialect::Sqlite);
        db.interrupt();
        lock.execute_batch("ROLLBACK").unwrap();

        // Keep interrupting while the worker reads the schema.
        s.spawn(|| {
            while reading.load(Ordering::Acquire) {
                db.interrupt();
                thread::sleep(Duration::from_micros(50));
            }
        });
        let schema = futures::executor::block_on(schema);
        reading.store(false, Ordering::Release);
        (schema, later)
    });

    let schema = schema.unwrap();
    let main = &schema.databases[0];
    assert_eq!(main.tables.len(), 300);
    for table in &main.tables {
        assert_eq!(table.columns.len(), 3, "{}", table.name);
        assert_eq!(table.indexes.len(), 1, "{}", table.name);
    }
    assert_eq!(
        support::to_end(&later),
        [
            RunEvent::Error {
                index: 0,
                error: DbError::Interrupted
            },
            RunEvent::Finished
        ]
    );
}
