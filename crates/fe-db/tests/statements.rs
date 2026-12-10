//! Splitting SQL into statements, and finding the ones a caret or a
//! selection runs.

use fe_db::{Dialect, Statement, statement_at, statements, statements_in};

use Dialect::{Mysql, Postgres, Sqlite};

fn texts(text: &str, dialect: Dialect) -> Vec<&str> {
    statements(text, dialect)
        .iter()
        .map(|s| s.text(text))
        .collect()
}

fn at(text: &str, offset: usize) -> Option<&str> {
    statement_at(text, offset, Sqlite).map(|s| &text[s.range])
}

#[test]
fn splits_at_semicolons_outside_literals_and_comments() {
    let text = "SELECT 'a;b', \"x;y\", `q;r`, [s;t] -- c;\nFROM t;\n\
                /* d; */ SELECT 'it''s; here';\n  SELECT 3";
    assert_eq!(
        texts(text, Sqlite),
        [
            "SELECT 'a;b', \"x;y\", `q;r`, [s;t] -- c;\nFROM t;",
            "SELECT 'it''s; here';",
            "SELECT 3",
        ]
    );

    // Postgres has no backtick or bracket quotes.
    assert_eq!(texts("SELECT `a;b`", Postgres), ["SELECT `a;", "b`"]);
    assert_eq!(texts("SELECT a[1;2]", Postgres), ["SELECT a[1;", "2]"]);
    // MySQL escapes with backslashes and comments with `#`.
    assert_eq!(
        texts("SELECT 'a\\';b'; # c;\nSELECT 2", Mysql),
        ["SELECT 'a\\';b';", "SELECT 2"]
    );
    // An unterminated literal runs to the end.
    assert_eq!(
        texts("SELECT 'a; SELECT 2;", Sqlite),
        ["SELECT 'a; SELECT 2;"]
    );
}

#[test]
fn a_trigger_body_is_one_statement() {
    let text = "CREATE TRIGGER t AFTER INSERT ON a BEGIN \
                UPDATE b SET n = CASE WHEN 1 THEN 2 END; INSERT INTO c VALUES (1); END; \
                SELECT 1;";
    let found = texts(text, Sqlite);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("CREATE TRIGGER") && found[0].ends_with("END;"));
    assert_eq!(found[1], "SELECT 1;");

    let temp = "create temp trigger t before delete on a begin delete from b; end; select 1";
    assert_eq!(texts(temp, Sqlite).len(), 2);
    // SQLite lets `begin` and `end` be names: only `; END ;` ends a trigger.
    let names = "CREATE TRIGGER begin AFTER INSERT ON a BEGIN UPDATE b SET end = 1; \
                 INSERT INTO b VALUES (2); END; SELECT 1;";
    assert_eq!(texts(names, Sqlite).len(), 2, "{:?}", texts(names, Sqlite));
    let explain = "EXPLAIN CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; END; SELECT 2;";
    assert_eq!(texts(explain, Sqlite).len(), 2);
}

#[test]
fn bind_parameters_are_opaque() {
    // SQLite's Tcl-style parameters may hold `::` and a `(…)` suffix.
    assert_eq!(
        texts("SELECT $p(a;b); SELECT :a::b(c;d), @e; SELECT 3", Sqlite),
        ["SELECT $p(a;b);", "SELECT :a::b(c;d), @e;", "SELECT 3"]
    );
    // A SQLite name may hold `$`, under each prefix.
    for prefix in ["$", ":", "@"] {
        let text = format!("SELECT {prefix}a$(a;b); SELECT 2;");
        assert_eq!(
            texts(&text, Sqlite),
            [format!("SELECT {prefix}a$(a;b);").as_str(), "SELECT 2;"]
        );
    }
    assert_eq!(
        texts("SELECT $1; SELECT $2", Postgres),
        ["SELECT $1;", "SELECT $2"]
    );
}

#[test]
fn postgres_dollar_quotes_and_nested_comments() {
    let function = "CREATE FUNCTION f() RETURNS int AS $fn$ BEGIN; RETURN 1; END $fn$ \
                    LANGUAGE plpgsql; SELECT $1;";
    assert_eq!(
        texts(function, Postgres),
        [
            "CREATE FUNCTION f() RETURNS int AS $fn$ BEGIN; RETURN 1; END $fn$ \
             LANGUAGE plpgsql;",
            "SELECT $1;",
        ]
    );
    assert_eq!(texts("SELECT $$a;b$$;", Postgres), ["SELECT $$a;b$$;"]);

    let comment = "/* a /* b; */ c; */ SELECT 1; SELECT 2;";
    assert_eq!(texts(comment, Postgres), ["SELECT 1;", "SELECT 2;"]);
    // Under SQLite the first `*/` closes the comment.
    assert_eq!(texts(comment, Sqlite), ["c;", "*/ SELECT 1;", "SELECT 2;"]);
}

#[test]
fn statement_at_finds_the_caret_statement() {
    let text = "SELECT 1;  -- one\n\nSELECT\n  2;\nSELECT 3";
    let two = text.find("SELECT\n").unwrap();
    let three = text.find("SELECT 3").unwrap();

    assert_eq!(at(text, 0), Some("SELECT 1;"));
    assert_eq!(at(text, 4), Some("SELECT 1;"));
    assert_eq!(at(text, two + 9), Some("SELECT\n  2;"));
    assert_eq!(at(text, three + 3), Some("SELECT 3"));
    // At the end of the last, unterminated statement.
    assert_eq!(at(text, text.len()), Some("SELECT 3"));

    // Just past the `;`, after spaces, and inside the comment that follows.
    assert_eq!(at(text, 9), Some("SELECT 1;"));
    assert_eq!(at(text, 11), Some("SELECT 1;"));
    assert_eq!(at(text, text.find("one").unwrap()), Some("SELECT 1;"));
    // Just past a `;` at the end of its line.
    assert_eq!(at(text, two + 11), Some("SELECT\n  2;"));

    // Between the two characters that open a trailing comment.
    assert_eq!(at("SELECT 1; -- comment", 11), Some("SELECT 1;"));
    assert_eq!(at("SELECT 1; /* comment */", 11), Some("SELECT 1;"));

    // On the blank line between two statements.
    assert_eq!(at(text, text.find("\n\n").unwrap() + 1), None);
    // Words after the `;` on its line.
    assert_eq!(at("SELECT 1; x", 10), Some("x"));
    assert_eq!(at("SELECT 1; SELECT 2;", 9), Some("SELECT 1;"));
    assert_eq!(at("SELECT 1; SELECT 2;", 10), Some("SELECT 2;"));
    assert_eq!(at("SELECT 1;SELECT 2;", 9), Some("SELECT 2;"));
}

#[test]
fn a_selection_runs_its_statements() {
    let text = "SELECT 1;\nSELECT 2;\nSELECT 3 FROM t;\nSELECT 4;";
    let end = text.find("FROM").unwrap();
    let found: Vec<&str> = statements_in(text, 0..end, Sqlite)
        .iter()
        .map(|s| s.text(text))
        .collect();
    assert_eq!(found, ["SELECT 1;", "SELECT 2;", "SELECT 3"]);

    // Inside one statement, the selected part alone.
    let start = text.find("2").unwrap();
    assert_eq!(
        statements_in(text, start..start + 1, Sqlite),
        [Statement {
            range: start..start + 1
        }]
    );
    // Whitespace between statements selects nothing.
    assert_eq!(statements_in(text, 9..10, Sqlite), []);
}

#[test]
fn comment_only_statements_are_dropped() {
    let text = "-- header\n;\n/* only */;; SELECT 1; -- after\n/* tail */";
    assert_eq!(texts(text, Sqlite), ["SELECT 1;"]);
    assert_eq!(texts("  \n-- nothing", Sqlite), Vec::<&str>::new());
}
