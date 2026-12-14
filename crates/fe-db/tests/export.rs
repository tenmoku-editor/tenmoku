//! Export: CSV, JSON and TSV writing, running a statement to its last row, and the
//! schema and transaction state around it.

mod support;

use fe_db::{
    Batch, Column, Database, Dialect, JsonWriter, RunEvent, Value, tsv_line, write_csv, write_json,
};
use futures::executor::block_on;
use support::{fixture, next, open, rows, to_end};

fn columns(names: &[&str]) -> Vec<Column> {
    (names.iter())
        .map(|name| Column {
            name: (*name).to_owned(),
            decl_type: None,
        })
        .collect()
}

/// `sql`'s every row through [`Database::run_all`] into CSV: the file and
/// the row count.
fn csv(db: &Database, sql: &str) -> (String, u64) {
    let mut out = Vec::new();
    let mut names = Vec::new();
    let total = block_on(db.run_all(sql.to_owned()).each(|batch| match batch {
        Batch::Columns(found) => {
            names = found.to_vec();
            fe_db::write_csv_header(&mut out, found)
        }
        Batch::Rows(page) => write_csv(&mut out, &names, page),
    }))
    .unwrap();
    (String::from_utf8(out).unwrap(), total)
}

#[test]
fn csv_quotes_as_rfc4180() {
    let text = |t: &str| Value::Text(t.to_owned());
    let rows = vec![
        vec![text("a,b"), text("say \"hi\""), text("two\r\nlines")],
        vec![text("lf\nonly"), Value::Null, Value::Blob(vec![0, 255])],
        vec![text("plain"), Value::Integer(-3), Value::Real(1.0)],
    ];
    let columns = columns(&["x", "y,z", "w"]);
    let mut out = Vec::new();
    fe_db::write_csv_header(&mut out, &columns).unwrap();
    write_csv(&mut out, &columns, &rows).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "x,\"y,z\",w\r\n\
         \"a,b\",\"say \"\"hi\"\"\",\"two\r\nlines\"\r\n\
         \"lf\nonly\",,00ff\r\n\
         plain,-3,1.0\r\n"
    );
    assert_eq!(tsv_line(&rows[0]), "a,b\tsay \"hi\"\ttwo  lines");
}

#[test]
fn run_all_streams_every_row() {
    let (_dir, path) = fixture("");
    let db = open(&path, true);
    let sql = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 25000)
               SELECT x FROM c";
    let mut pages = 0;
    let total = block_on(db.run_all(sql.to_owned()).each(|batch| {
        if let Batch::Rows(page) = batch {
            assert!(page.len() <= fe_db::PAGE);
            pages += 1;
        }
        Ok(())
    }))
    .unwrap();
    assert_eq!((total, pages), (25_000, 50));
    let (file, total) = csv(&db, sql);
    assert_eq!(total, 25_000);
    assert_eq!(file.lines().count(), 25_001);
    assert!(file.ends_with("\r\n25000\r\n"));
}

#[test]
fn json_keeps_types_and_dedupes_names() {
    let (_dir, path) = fixture("");
    let db = open(&path, true);
    let mut out = Vec::new();
    let mut writer = None;
    block_on(
        db.run_all("SELECT 1 AS a, 1.5 AS a, NULL AS b, x'00ff' AS c".to_owned())
            .each(|batch| match batch {
                Batch::Columns(columns) => {
                    writer = Some(JsonWriter::begin(&mut out, columns)?);
                    Ok(())
                }
                Batch::Rows(page) => writer.as_mut().unwrap().rows(&mut out, page),
            }),
    )
    .unwrap();
    writer.unwrap().end(&mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        r#"[{"a":1,"a_2":1.5,"b":null,"c":"00ff"}]"#
    );

    // A suffix that's a column's own name is passed over, text is escaped,
    // and rows are separated, across pages too.
    let columns = columns(&["a", "a_2", "a"]);
    let row = vec![
        Value::Text("\"\n".to_owned()),
        Value::Real(f64::INFINITY),
        Value::Integer(i64::MIN),
    ];
    let mut out = Vec::new();
    write_json(&mut out, &columns, &[row.clone(), row]).unwrap();
    let object = r#"{"a":"\"\n","a_2":null,"a_3":-9223372036854775808}"#;
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("[{object},{object}]")
    );
    let mut out = Vec::new();
    write_json(&mut out, &columns, &[]).unwrap();
    assert_eq!(out, b"[]");
}

/// A run says when its connection holds state another one wouldn't have.
#[test]
fn a_run_tells_of_session_only_state() {
    let session_only = |db: &Database, sql: &str| {
        let run = db.run(sql.to_owned(), Dialect::Sqlite);
        let events = to_end(&run);
        let failed = |event: &RunEvent| matches!(event, RunEvent::Error { .. });
        assert!(!events.iter().any(failed), "{sql}: {events:?}");
        run.session_only()
    };
    let (_dir, path) = fixture("CREATE TABLE t (x);");
    for change in [
        "CREATE TEMP TABLE t (x)",
        "CREATE TEMP VIEW v AS SELECT 1",
        "ATTACH ':memory:' AS aux",
        "PRAGMA case_sensitive_like = 1",
        "PRAGMA main.reverse_unordered_selects(1)",
    ] {
        let db = open(&path, false);
        assert!(!session_only(&db, "SELECT * FROM t"), "{change}");
        rows(&db, change);
        assert!(session_only(&db, "SELECT * FROM t"), "{change}");
        // In the same run too.
        let db = open(&path, false);
        assert!(
            session_only(&db, &format!("{change}; SELECT * FROM t")),
            "{change}"
        );
    }
    // A setting that shapes no other query, and a read of one that does.
    let db = open(&path, false);
    rows(&db, "PRAGMA foreign_keys = ON; PRAGMA case_sensitive_like");
    assert!(!session_only(&db, "SELECT * FROM t"));
    // Reading what's the connection's own, however it's read.
    rows(&db, "CREATE VIEW counted AS SELECT total_changes() AS n");
    for read in [
        "PRAGMA foreign_keys",
        "SELECT * FROM pragma_foreign_keys",
        "SELECT count(*) FROM pragma_foreign_keys",
        "SELECT last_insert_rowid()",
        "SELECT CHANGES()",
        "SELECT total_changes()",
        "SELECT * FROM counted",
    ] {
        assert!(session_only(&db, read), "{read}");
        // It's the statement's alone: the next run is clear.
        assert!(!session_only(&db, "SELECT * FROM t"), "{read}");
    }
}

/// A TEMP trigger stays on the table it was made on, though a table or view
/// made later shadows the name.
#[test]
fn a_shadowed_temp_trigger_stays_on_its_table() {
    let (_dir, path) = fixture("CREATE TABLE t (x); CREATE TABLE u (x); CREATE TABLE log (x);");
    let db = open(&path, false);
    rows(
        &db,
        "CREATE TEMP TRIGGER on_t AFTER UPDATE ON t BEGIN SELECT 1; END;
         CREATE TEMP TRIGGER on_u AFTER INSERT ON u BEGIN DELETE FROM log; END;
         CREATE TEMP TABLE t (x);
         CREATE TEMP VIEW u AS SELECT 1 AS x",
    );
    let schema = block_on(db.schema()).unwrap();
    let triggers: Vec<(String, String, Vec<String>)> = (schema.databases.iter())
        .flat_map(|d| {
            (d.tables.iter().chain(&d.views))
                .filter(|table| !table.triggers.is_empty())
                .map(|table| (d.name.clone(), table.name.clone(), table.triggers.clone()))
        })
        .collect();
    assert_eq!(
        triggers,
        [
            ("main".into(), "t".into(), vec!["on_t".into()]),
            ("main".into(), "u".into(), vec!["on_u".into()]),
        ]
    );
}

/// Dropping a run's events while a write holds rows rolls its transaction
/// back, and the connection says it's no longer in one.
#[test]
fn an_abandoned_write_publishes_the_transaction_state() {
    let (_dir, path) = fixture("CREATE TABLE t (x);");
    let db = open(&path, false);
    rows(&db, "BEGIN");
    assert!(db.in_transaction());
    let run = db.run(
        "INSERT INTO t WITH RECURSIVE c(x) AS
         (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 2000) SELECT x FROM c RETURNING x"
            .to_owned(),
        Dialect::Sqlite,
    );
    while !matches!(next(&run), RunEvent::StatementDone { .. }) {}
    run.events.close();
    run.fetch(10);
    // Read once the run is over.
    block_on(db.schema()).unwrap();
    assert!(!db.in_transaction());
    assert_eq!(rows(&db, "SELECT count(*) FROM t"), [[Value::Integer(0)]]);
}
