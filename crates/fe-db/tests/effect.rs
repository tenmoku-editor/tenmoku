//! What a statement does.

use fe_db::{Destructive, Dialect, Effect, effect};

use Destructive::{AlterDrop, DeleteWithoutWhere, Drop, Truncate, UpdateWithoutWhere};
use Dialect::{Postgres, Sqlite};

fn sqlite(statement: &str) -> Effect {
    effect(statement, Sqlite)
}

#[test]
fn reads_writes_and_schema() {
    for read in [
        "SELECT * FROM t",
        "SELECT 1;",
        "VALUES (1)",
        "EXPLAIN QUERY PLAN SELECT 1",
        "EXPLAIN DELETE FROM t",
        "PRAGMA user_version",
        "PRAGMA main.user_version;",
        "PRAGMA table_info(t)",
        "PRAGMA main.index_list(t)",
        "(SELECT 1) UNION (SELECT 2)",
    ] {
        assert_eq!(sqlite(read), Effect::Read, "{read}");
    }
    for write in [
        "PRAGMA user_version = 1",
        "PRAGMA journal_mode(WAL)",
        "PRAGMA optimize",
        "INSERT INTO t VALUES (1)",
        "INSERT OR REPLACE INTO t VALUES (1)",
        "INSERT INTO t VALUES (1) ON CONFLICT (a) DO UPDATE SET b = 2",
        "REPLACE INTO t VALUES (1)",
        "UPDATE t SET a = 1 WHERE id = 2",
        "VACUUM",
    ] {
        assert_eq!(sqlite(write), Effect::Write, "{write}");
    }
    for schema in [
        "CREATE TABLE t (a)",
        "CREATE TRIGGER t AFTER INSERT ON a BEGIN DELETE FROM b; END;",
        "ALTER TABLE t ADD COLUMN c",
        "ATTACH DATABASE 'x.db' AS x",
        "DETACH x",
    ] {
        assert_eq!(sqlite(schema), Effect::Schema, "{schema}");
    }
    for transaction in ["BEGIN", "COMMIT;", "ROLLBACK TO s", "SAVEPOINT s", "END"] {
        assert_eq!(sqlite(transaction), Effect::Transaction, "{transaction}");
    }
    // A quoted pragma name counts as the name it quotes.
    for read in [
        "PRAGMA \"table_info\"(t)",
        "PRAGMA [main].[table_info](t)",
        "PRAGMA 'index_list'(t)",
    ] {
        assert_eq!(sqlite(read), Effect::Read, "{read}");
    }
    for write in ["PRAGMA \"incremental_vacuum\"", "PRAGMA `optimize`"] {
        assert_eq!(sqlite(write), Effect::Write, "{write}");
    }
    assert_eq!(effect("SHOW TABLES", Dialect::Mysql), Effect::Read);
    assert_eq!(effect("START TRANSACTION", Postgres), Effect::Transaction);
}

#[test]
fn destructive_statements() {
    let destructive = |s| sqlite(s);
    assert_eq!(destructive("DROP TABLE t"), Effect::Destructive(Drop));
    assert_eq!(destructive("TRUNCATE t"), Effect::Destructive(Truncate));
    assert_eq!(
        destructive("ALTER TABLE t DROP COLUMN c"),
        Effect::Destructive(AlterDrop)
    );
    assert_eq!(
        destructive("DELETE FROM t"),
        Effect::Destructive(DeleteWithoutWhere)
    );
    assert_eq!(
        destructive("UPDATE t SET a = 1;"),
        Effect::Destructive(UpdateWithoutWhere)
    );
    assert_eq!(sqlite("DELETE FROM t WHERE id = 1"), Effect::Write);
    assert_eq!(
        sqlite("DELETE FROM t WHERE id IN (SELECT id FROM u WHERE x)"),
        Effect::Write
    );
    // The only WHERE is the subquery's.
    assert_eq!(
        sqlite("UPDATE t SET a = (SELECT b FROM u WHERE c)"),
        Effect::Destructive(UpdateWithoutWhere)
    );
    // A WHERE in a literal or a comment doesn't count.
    assert_eq!(
        sqlite("DELETE FROM t -- WHERE id = 1\n"),
        Effect::Destructive(DeleteWithoutWhere)
    );
    assert_eq!(
        sqlite("UPDATE t SET a = 'WHERE'"),
        Effect::Destructive(UpdateWithoutWhere)
    );
    // Nor does a bind parameter named `where`.
    assert_eq!(
        sqlite("UPDATE t SET a = :where"),
        Effect::Destructive(UpdateWithoutWhere)
    );
    assert_eq!(
        sqlite("UPDATE t SET a = @where"),
        Effect::Destructive(UpdateWithoutWhere)
    );
    assert_eq!(
        sqlite("DELETE FROM t RETURNING $where"),
        Effect::Destructive(DeleteWithoutWhere)
    );
}

#[test]
fn with_heads_its_statement() {
    assert_eq!(
        sqlite("WITH x AS (SELECT 1) DELETE FROM t"),
        Effect::Destructive(DeleteWithoutWhere)
    );
    assert_eq!(sqlite("WITH x AS (SELECT 1) SELECT * FROM x"), Effect::Read);
    assert_eq!(
        sqlite(
            "WITH RECURSIVE x(n) AS (SELECT 1 UNION SELECT n + 1 FROM x), y AS (VALUES (2)) \
                INSERT INTO t SELECT n FROM x"
        ),
        Effect::Write
    );
    assert_eq!(
        effect(
            "WITH x AS NOT MATERIALIZED (SELECT 1) UPDATE t SET a = 1 WHERE b",
            Postgres
        ),
        Effect::Write
    );
    // A query named `materialized`, with a column list.
    assert_eq!(
        sqlite("WITH materialized(n) AS (SELECT 1) SELECT * FROM materialized"),
        Effect::Read
    );
    // A Postgres query that changes rows counts, though a SELECT heads it.
    assert_eq!(
        effect(
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
            Postgres
        ),
        Effect::Destructive(DeleteWithoutWhere)
    );
}

#[test]
fn leading_comments_and_case() {
    assert_eq!(sqlite("-- note\n/* x */ select 1"), Effect::Read);
    assert_eq!(
        sqlite("/* a */ delete from t"),
        Effect::Destructive(DeleteWithoutWhere)
    );
    assert_eq!(sqlite("Drop Table t"), Effect::Destructive(Drop));
}

#[test]
fn unknown_is_not_read_only() {
    assert_eq!(sqlite("REINDEX t"), Effect::Unknown);
    assert_eq!(sqlite(""), Effect::Unknown);
    assert_eq!(sqlite("-- only a comment"), Effect::Unknown);
    assert!(!Effect::Unknown.is_read_only());
    assert!(Effect::Read.is_read_only());
    assert!(Effect::Transaction.is_read_only());
    assert!(!Effect::Write.is_read_only());
    assert!(!Effect::Schema.is_read_only());
    assert!(!Effect::Destructive(Drop).is_read_only());
}

#[test]
fn statements_that_run_or_write_under_a_read_keyword() {
    // Outside SQLite, EXPLAIN ANALYZE runs its statement.
    assert_eq!(
        effect("EXPLAIN ANALYZE DELETE FROM t", Postgres),
        Effect::Destructive(DeleteWithoutWhere)
    );
    assert_eq!(
        effect(
            "EXPLAIN (ANALYZE, BUFFERS) UPDATE t SET a = 1 WHERE b",
            Postgres
        ),
        Effect::Write
    );
    assert_eq!(effect("EXPLAIN ANALYZE SELECT 1", Postgres), Effect::Read);
    assert_eq!(
        effect("EXPLAIN (COSTS) DELETE FROM t", Postgres),
        Effect::Read
    );
    for on in [
        "EXPLAIN (ANALYZE TRUE) DELETE FROM t",
        "EXPLAIN (ANALYZE 1) DELETE FROM t",
        "EXPLAIN (ANALYZE E'on') DELETE FROM t",
        "EXPLAIN (ANALYZE $$true$$) DELETE FROM t",
    ] {
        assert_eq!(
            effect(on, Postgres),
            Effect::Destructive(DeleteWithoutWhere),
            "{on}"
        );
    }
    for off in [
        "EXPLAIN (ANALYZE FALSE) DELETE FROM t",
        "EXPLAIN (ANALYZE off, COSTS) DELETE FROM t",
        "EXPLAIN (COSTS, ANALYZE 0) DELETE FROM t",
        "EXPLAIN (ANALYZE 'false') DELETE FROM t",
        "EXPLAIN (ANALYZE \"off\") DELETE FROM t",
        "EXPLAIN (ANALYZE E'false') DELETE FROM t",
        "EXPLAIN (ANALYZE E'\\x66al\\163e') DELETE FROM t",
        "EXPLAIN (ANALYZE E'\\u006ff\\x66') DELETE FROM t",
        "EXPLAIN (ANALYZE $$false$$) DELETE FROM t",
        "EXPLAIN (ANALYZE $o$off$o$) DELETE FROM t",
        "EXPLAIN (ANALYZE 00) DELETE FROM t",
        "EXPLAIN (ANALYZE 0x0) DELETE FROM t",
        "EXPLAIN (ANALYZE 0_0) DELETE FROM t",
        "EXPLAIN (ANALYZE -0) DELETE FROM t",
    ] {
        assert_eq!(effect(off, Postgres), Effect::Read, "{off}");
    }
    // SELECT … INTO makes a table.
    assert_eq!(effect("SELECT * INTO u FROM t", Postgres), Effect::Write);
}
