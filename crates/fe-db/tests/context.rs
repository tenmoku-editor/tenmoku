//! What completing at a caret in a statement offers.

use fe_db::{CompletionContext, Dialect, RelationRef, completion_context, identifier, relations};

use CompletionContext::{Columns, ColumnsOf, Relations};

/// The context at `|` in `marked`, with the `|` taken out, and the text.
fn at_with(marked: &str, dialect: Dialect) -> (CompletionContext, String) {
    let offset = marked.find('|').expect("a caret");
    let text = marked.replacen('|', "", 1);
    (completion_context(&text, offset, dialect), text)
}

fn at(marked: &str) -> CompletionContext {
    at_with(marked, Dialect::Sqlite).0
}

/// What the context's prefix covers.
fn prefix(marked: &str) -> String {
    let (context, text) = at_with(marked, Dialect::Sqlite);
    let range = match context {
        Relations { prefix } | ColumnsOf { prefix, .. } | Columns { prefix, .. } => prefix,
        CompletionContext::None => panic!("no context in {marked:?}"),
    };
    text[range].to_owned()
}

fn rel(schema: Option<&str>, name: &str, alias: Option<&str>) -> RelationRef {
    RelationRef {
        schema: schema.map(str::to_owned),
        name: name.to_owned(),
        alias: alias.map(str::to_owned),
    }
}

fn is_relations(context: &CompletionContext) -> bool {
    matches!(context, Relations { .. })
}

#[test]
fn relations_after_from_and_join() {
    for marked in [
        "SELECT * FROM |",
        "SELECT * FROM us|",
        "select * from users u join |",
        "SELECT * FROM users u LEFT OUTER JOIN o|",
        "SELECT * FROM users u, |",
        "SELECT * FROM users AS u, ord|",
        "DELETE FROM |",
        "INSERT INTO |",
        "INSERT OR REPLACE INTO |",
        "UPDATE |",
        "DROP TABLE |",
        "SELECT * FROM t WHERE id IN (SELECT user_id FROM |)",
    ] {
        assert!(is_relations(&at(marked)), "{marked}: {:?}", at(marked));
    }
    assert_eq!(prefix("SELECT * FROM us|"), "us");
    assert_eq!(prefix("SELECT * FROM users u JOIN |"), "");

    // An alias, a new table's name, or past the relation: nothing.
    for marked in [
        "SELECT * FROM users |",
        "SELECT * FROM users u|",
        "SELECT * FROM users AS |",
        "CREATE TABLE |",
        "SELECT * FROM (|",
        "|",
        "SEL|",
        "SELECT 1;|",
    ] {
        assert_eq!(at(marked), CompletionContext::None, "{marked}");
    }
}

#[test]
fn aliases_resolve() {
    let marked = "SELECT u.| FROM users u JOIN orders o ON u.id = o.user_id";
    assert_eq!(
        at(marked),
        ColumnsOf {
            qualifier: "u".to_owned(),
            prefix: 9..9,
        }
    );
    assert_eq!(prefix("SELECT o.us| FROM orders o"), "us");
    let (_, text) = at_with(marked, Dialect::Sqlite);
    assert_eq!(
        relations(&text, Dialect::Sqlite),
        [
            rel(None, "users", Some("u")),
            rel(None, "orders", Some("o"))
        ]
    );
    assert!(relations(&text, Dialect::Sqlite)[0].is_aliased("U"));
    assert_eq!(
        relations("SELECT * FROM users AS u, orders", Dialect::Sqlite),
        [rel(None, "users", Some("u")), rel(None, "orders", None)]
    );
    // In ON, past the joined table.
    assert!(matches!(
        at("SELECT * FROM users u JOIN orders o ON o.|"),
        ColumnsOf { qualifier, .. } if qualifier == "o"
    ));
}

#[test]
fn columns_in_where_know_the_statements_tables() {
    let both = vec![
        rel(None, "users", Some("u")),
        rel(None, "orders", Some("o")),
    ];
    for marked in [
        "SELECT * FROM users u JOIN orders o ON u.id = o.user_id WHERE |",
        "SELECT * FROM users u JOIN orders o ON u.id = o.user_id WHERE u.id = 1 AND na|",
        "SELECT |, total FROM users u JOIN orders o ON u.id = o.user_id",
        "SELECT count(|) FROM users u JOIN orders o ON 1",
        "SELECT * FROM users u JOIN orders o ON |",
        "SELECT * FROM users u JOIN orders o ON 1 GROUP BY a, |",
        "SELECT * FROM users u JOIN orders o ON 1 ORDER BY |",
        "SELECT * FROM users u JOIN orders o ON 1 HAVING |",
    ] {
        match at(marked) {
            Columns { relations, .. } => assert_eq!(relations, both, "{marked}"),
            other => panic!("{marked}: {other:?}"),
        }
    }
    assert_eq!(prefix("SELECT * FROM users WHERE id = 1 AND na|"), "na");
    match at("UPDATE users SET name = 'x' WHERE |") {
        Columns { relations, .. } => assert_eq!(relations, [rel(None, "users", None)]),
        other => panic!("{other:?}"),
    }
    match at("UPDATE OR IGNORE users SET |") {
        Columns { relations, .. } => assert_eq!(relations, [rel(None, "users", None)]),
        other => panic!("{other:?}"),
    }

    // After a name or a value, an alias or an operator goes.
    for marked in [
        "SELECT id |FROM users",
        "SELECT * FROM users WHERE id |",
        "SELECT * FROM users WHERE id = 1 |",
        "SELECT name AS |FROM users",
        "SELECT * FROM users LIMIT |",
        "INSERT INTO users (name) VALUES (|)",
    ] {
        assert_eq!(at(marked), CompletionContext::None, "{marked}");
    }
}

#[test]
fn nothing_in_strings_or_comments() {
    for marked in [
        "SELECT * FROM users WHERE name = 'FROM |",
        "SELECT * FROM users WHERE name = 'a|'",
        "SELECT * FROM -- pick |",
        "SELECT * FROM /* pick | */ users",
        "SELECT * FROM /* pick |",
        "SELECT \"na|\" FROM users",
        "SELECT [na| FROM users",
    ] {
        assert_eq!(at(marked), CompletionContext::None, "{marked}");
    }
    // Past them, as usual.
    assert!(is_relations(&at("SELECT * FROM -- pick\n|")));
    assert!(is_relations(&at("SELECT * FROM /* pick */ |")));
    assert!(matches!(
        at("SELECT * FROM users WHERE name = 'a' AND |"),
        Columns { .. }
    ));
    // MySQL's `#` comment, Postgres's nested one and dollar quotes.
    let none = |marked, dialect| at_with(marked, dialect).0 == CompletionContext::None;
    assert!(none("SELECT * FROM # pick |", Dialect::Mysql));
    assert!(none("SELECT * FROM /* a /* b */ |", Dialect::Postgres));
    assert!(none("SELECT $$ FROM |", Dialect::Postgres));
    // A `FROM` in a literal names no table.
    assert_eq!(
        relations("SELECT 'FROM x' FROM users -- JOIN y", Dialect::Sqlite),
        [rel(None, "users", None)]
    );
}

#[test]
fn insert_into_column_list() {
    for marked in [
        "INSERT INTO users (|",
        "INSERT INTO users (id, |) VALUES (1, 'a')",
        "INSERT INTO main.users (id, na|",
        "REPLACE INTO users (|)",
    ] {
        match at(marked) {
            Columns { relations, .. } => {
                assert_eq!(relations.len(), 1, "{marked}");
                assert_eq!(relations[0].name, "users", "{marked}");
            }
            other => panic!("{marked}: {other:?}"),
        }
    }
    assert_eq!(prefix("INSERT INTO users (id, na|"), "na");
    // Its table counts among the statement's.
    assert_eq!(
        relations("INSERT INTO users (id) SELECT id FROM old", Dialect::Sqlite),
        [rel(None, "users", None), rel(None, "old", None)]
    );
}

#[test]
fn quoted_and_schema_qualified_names() {
    assert_eq!(
        relations(
            r#"SELECT * FROM main.users u JOIN "Order Lines" AS "o l" ON 1 JOIN [aux].`t` x"#,
            Dialect::Sqlite
        ),
        [
            rel(Some("main"), "users", Some("u")),
            rel(None, "Order Lines", Some("o l")),
            rel(Some("aux"), "t", Some("x")),
        ]
    );
    // A table-valued function and a subquery name no table.
    assert_eq!(
        relations(
            "SELECT * FROM json_each(x) j, (SELECT 1) s, users",
            Dialect::Sqlite
        ),
        [rel(None, "users", None)]
    );
    // A quoted alias qualifies.
    assert!(matches!(
        at(r#"SELECT "o l".| FROM "Order Lines" "o l""#),
        ColumnsOf { qualifier, .. } if qualifier == "o l"
    ));
    // After `schema.` where a table goes, the prefix takes in the schema.
    assert_eq!(prefix("SELECT * FROM main.us|"), "main.us");
    assert_eq!(prefix("SELECT * FROM users, aux.|"), "aux.");
    assert!(is_relations(&at("SELECT * FROM users, aux.|")));

    // What needs quotes to be written is quoted.
    assert_eq!(identifier("user_id"), "user_id");
    assert_eq!(identifier("Order Lines"), "\"Order Lines\"");
    assert_eq!(identifier("order"), "\"order\"");
    assert_eq!(identifier("1st"), "\"1st\"");
    assert_eq!(identifier("a\"b"), "\"a\"\"b\"");
}
