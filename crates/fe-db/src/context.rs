//! What completing at a caret in a statement should offer: table and view
//! names, a relation's columns, or the statement's columns. Read lexically
//! with the statement scanner ([`crate::statements`]), never parsed, so it
//! works on the half-typed statement a caret is in.

use std::borrow::Cow;
use std::ops::Range;

use crate::statements::{Dialect, Lexer, Token, TokenKind};

/// What a caret in a statement is completing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletionContext {
    /// A table or view name: after `FROM`, `JOIN`, `INTO`, `UPDATE`,
    /// `TABLE`, or a `FROM` list's `,`. After `schema.` there, `prefix`
    /// starts at the schema.
    Relations { prefix: Range<usize> },
    /// A column of the relation named or aliased `qualifier`: after `x.`.
    ColumnsOf {
        qualifier: String,
        prefix: Range<usize>,
    },
    /// A column of `relations`: in the `SELECT` list, `WHERE`, `ON`, `SET`,
    /// `GROUP BY`, `ORDER BY`, `HAVING`, `RETURNING`, or an `INSERT`'s
    /// column list.
    Columns {
        relations: Vec<RelationRef>,
        prefix: Range<usize>,
    },
    /// Nothing to offer: in a literal or comment, where a new name or alias
    /// goes, or where no clause asks for a name.
    None,
}

/// A table or view a statement names, as written there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RelationRef {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
}

impl RelationRef {
    /// Whether `qualifier` is this relation's alias, compared as SQLite
    /// does, ASCII case ignored.
    pub fn is_aliased(&self, qualifier: &str) -> bool {
        (self.alias.as_deref()).is_some_and(|alias| alias.eq_ignore_ascii_case(qualifier))
    }
}

/// What completing at byte `offset` of `statement`, one statement's text,
/// should offer. Each range is in `statement`'s bytes and ends at `offset`.
pub fn completion_context(statement: &str, offset: usize, dialect: Dialect) -> CompletionContext {
    let Some(head) = statement.get(..offset) else {
        return CompletionContext::None;
    };
    if in_literal_or_comment(head, dialect) {
        return CompletionContext::None;
    }
    let tokens: Vec<Token> = Lexer::new(head, dialect).collect();
    let typed = tokens
        .last()
        .filter(|t| t.kind == TokenKind::Word && t.range.end == offset);
    let prefix = typed.map_or(offset..offset, |t| t.range.clone());
    let before = &tokens[..tokens.len() - usize::from(typed.is_some())];
    let at = Context {
        text: statement,
        tokens: before,
    };
    let Some(prev) = before.last() else {
        return CompletionContext::None;
    };
    if prev.is_punct(statement, b'.') {
        return at.after_dot(prefix);
    }
    match at.clause(before.len()) {
        Some(Clause::ColumnList(relation)) => CompletionContext::Columns {
            relations: vec![relation],
            prefix,
        },
        Some(Clause::Keyword(keyword, ix)) => {
            at.after_keyword(&keyword, ix, prefix, || relations(statement, dialect))
        }
        None => CompletionContext::None,
    }
}

/// The tables and views `statement` reads or writes: those of its `FROM`
/// and `JOIN` clauses, subqueries' included, and its `UPDATE`'s, `INSERT
/// INTO`'s and `REPLACE INTO`'s table, each once, in order. A subquery in
/// `FROM` names none.
pub fn relations(statement: &str, dialect: Dialect) -> Vec<RelationRef> {
    let tokens: Vec<Token> = Lexer::new(statement, dialect).collect();
    let at = Context {
        text: statement,
        tokens: &tokens,
    };
    let mut out: Vec<RelationRef> = Vec::new();
    let mut push = |relation: RelationRef| {
        if !out.contains(&relation) {
            out.push(relation);
        }
    };
    for (ix, token) in tokens.iter().enumerate() {
        let word = |kw| token.is_word(statement, kw);
        if word("FROM") {
            let mut next = ix + 1;
            while let Some((relation, end)) = at.relation(next, true) {
                relation.map(&mut push);
                if !at.punct(end, b',') {
                    break;
                }
                next = end + 1;
            }
        } else if word("JOIN") || word("INTO") {
            if let Some((Some(relation), _)) = at.relation(ix + 1, word("JOIN")) {
                push(relation);
            }
        } else if word("UPDATE") {
            // `UPDATE OR IGNORE t`.
            let next = match at.word(ix + 1, "OR") {
                true => ix + 3,
                false => ix + 1,
            };
            if let Some((Some(relation), _)) = at.relation(next, false) {
                push(relation);
            }
        }
    }
    out
}

/// Whether the end of `head` is inside a literal, quoted name or comment:
/// a byte added there would be lexed as part of it.
fn in_literal_or_comment(head: &str, dialect: Dialect) -> bool {
    // A space first, so MySQL's `--` reads as a comment, then a byte that
    // is a token of its own anywhere else.
    let probe = format!("{head} ,");
    let last = Lexer::new(&probe, dialect).last();
    !last.is_some_and(|t| t.range.start == probe.len() - 1 && t.is_punct(&probe, b','))
}

/// Where in a statement a caret is, as the nearest keyword before it says.
enum Clause {
    /// The keyword, uppercased, and its token's index.
    Keyword(String, usize),
    /// In `INSERT INTO t (…)`'s column list.
    ColumnList(RelationRef),
}

/// Keywords that start a clause: the nearest one before a caret says what
/// it completes.
const CLAUSES: &[&str] = &[
    "SELECT",
    "FROM",
    "JOIN",
    "INTO",
    "UPDATE",
    "TABLE",
    "WHERE",
    "ON",
    "USING",
    "SET",
    "BY",
    "HAVING",
    "RETURNING",
    "VALUES",
    "LIMIT",
    "OFFSET",
    "WINDOW",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "WITH",
    "CREATE",
    "ALTER",
    "DROP",
    "PRAGMA",
];

/// Clauses that take a table or view name right after them.
const RELATION_CLAUSES: &[&str] = &["FROM", "JOIN", "INTO", "UPDATE", "TABLE"];

/// Clauses whose expressions name columns.
const COLUMN_CLAUSES: &[&str] = &[
    "SELECT",
    "WHERE",
    "ON",
    "USING",
    "SET",
    "BY",
    "HAVING",
    "RETURNING",
];

/// Words an expression may hold just before a column: after any other word
/// (a name, a number), a new name or a keyword goes.
const BEFORE_OPERAND: &[&str] = &[
    "AND", "OR", "NOT", "DISTINCT", "ALL", "CASE", "WHEN", "THEN", "ELSE", "IS", "IN", "LIKE",
    "GLOB", "REGEXP", "MATCH", "BETWEEN", "EXISTS", "ESCAPE", "COLLATE",
];

/// Words that end a relation in a `FROM` list rather than alias it.
const NOT_ALIASES: &[&str] = &[
    "WHERE",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
    "OUTER",
    "NATURAL",
    "ON",
    "USING",
    "GROUP",
    "ORDER",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "WINDOW",
    "SET",
    "VALUES",
    "DEFAULT",
    "SELECT",
    "RETURNING",
    "FROM",
    "INDEXED",
    "NOT",
    "WITH",
    "FOR",
    "AS",
];

/// A statement's tokens, read around a caret.
struct Context<'a> {
    text: &'a str,
    tokens: &'a [Token],
}

impl Context<'_> {
    fn punct(&self, ix: usize, byte: u8) -> bool {
        self.tokens
            .get(ix)
            .is_some_and(|t| t.is_punct(self.text, byte))
    }

    fn word(&self, ix: usize, keyword: &str) -> bool {
        self.tokens
            .get(ix)
            .is_some_and(|t| t.is_word(self.text, keyword))
    }

    fn is_any(&self, ix: usize, keywords: &[&str]) -> bool {
        keywords.iter().any(|kw| self.word(ix, kw))
    }

    fn name(&self, ix: usize) -> Option<String> {
        let token = self.tokens.get(ix)?;
        // A string isn't a name, though SQLite takes one for it.
        let string =
            token.kind == TokenKind::Quoted && self.text[token.range.clone()].starts_with('\'');
        (!string)
            .then(|| token.name(self.text))
            .flatten()
            .map(|name| name.into_owned())
    }

    /// The nearest clause keyword before token `end`, in its parentheses
    /// or, with none there, outside them.
    fn clause(&self, end: usize) -> Option<Clause> {
        let mut depth = 0usize;
        for ix in (0..end).rev() {
            let token = &self.tokens[ix];
            if token.is_punct(self.text, b')') {
                depth += 1;
            } else if token.is_punct(self.text, b'(') {
                if depth > 0 {
                    depth -= 1;
                } else if let Some(relation) = self.insert_target(ix) {
                    return Some(Clause::ColumnList(relation));
                }
            } else if depth == 0 && self.is_any(ix, CLAUSES) {
                let keyword = self.text[token.range.clone()].to_ascii_uppercase();
                return Some(Clause::Keyword(keyword, ix));
            }
        }
        None
    }

    /// The table an `INSERT INTO t (` names, when the `(` is token `open`.
    fn insert_target(&self, open: usize) -> Option<RelationRef> {
        let into = (0..open).rev().find(|&ix| self.word(ix, "INTO"))?;
        let (relation, end) = self.relation(into + 1, false)?;
        (end == open).then_some(relation).flatten()
    }

    /// What a caret just past `x.` completes.
    fn after_dot(&self, prefix: Range<usize>) -> CompletionContext {
        let dot = self.tokens.len() - 1;
        let Some(qualifier) = dot.checked_sub(1) else {
            return CompletionContext::None;
        };
        let Some(name) = self.name(qualifier) else {
            return CompletionContext::None;
        };
        let start = self.tokens[qualifier].range.start;
        if self.takes_relation(qualifier) {
            return CompletionContext::Relations {
                prefix: start..prefix.end,
            };
        }
        CompletionContext::ColumnsOf {
            qualifier: name,
            prefix,
        }
    }

    /// Whether a relation name goes at token `ix`.
    fn takes_relation(&self, ix: usize) -> bool {
        match self.clause(ix) {
            Some(Clause::Keyword(keyword, at)) => {
                // A new table's name goes after `CREATE [TEMP] TABLE`.
                let created = keyword == "TABLE"
                    && (at.checked_sub(1)).is_some_and(|before| {
                        self.is_any(before, &["CREATE", "TEMP", "TEMPORARY", "VIRTUAL"])
                    });
                RELATION_CLAUSES.contains(&keyword.as_str())
                    && !created
                    && (at + 1 == ix || keyword == "FROM" && self.punct(ix - 1, b','))
            }
            _ => false,
        }
    }

    /// What a caret completes in clause `keyword`, token `at`.
    fn after_keyword(
        &self,
        keyword: &str,
        at: usize,
        prefix: Range<usize>,
        relations: impl FnOnce() -> Vec<RelationRef>,
    ) -> CompletionContext {
        let next = self.tokens.len();
        if RELATION_CLAUSES.contains(&keyword) {
            return match self.takes_relation(next) {
                true => CompletionContext::Relations { prefix },
                false => CompletionContext::None,
            };
        }
        if !COLUMN_CLAUSES.contains(&keyword) || !self.takes_operand(next - 1, at) {
            return CompletionContext::None;
        }
        CompletionContext::Columns {
            relations: relations(),
            prefix,
        }
    }

    /// Whether an operand may follow token `prev`, in the clause at token
    /// `clause`: it isn't a name, number, literal, `)` or `;`.
    fn takes_operand(&self, prev: usize, clause: usize) -> bool {
        let token = &self.tokens[prev];
        match token.kind {
            TokenKind::Word => prev == clause || self.is_any(prev, BEFORE_OPERAND),
            TokenKind::Quoted | TokenKind::Parameter => false,
            TokenKind::Punct => !self.punct(prev, b')') && !self.punct(prev, b';'),
        }
    }

    /// The relation starting at token `ix` of a `FROM` list, a `JOIN`, or
    /// an `UPDATE`'s or `INSERT INTO`'s table, and the token after it: `None`
    /// for a subquery, or with `calls` a function's call, which name none.
    /// `None` with no relation there.
    fn relation(&self, mut ix: usize, calls: bool) -> Option<(Option<RelationRef>, usize)> {
        while self.word(ix, "ONLY") || self.word(ix, "LATERAL") {
            ix += 1;
        }
        let mut found = None;
        if self.punct(ix, b'(') {
            ix = self.after_parens(ix);
        } else {
            if self.is_any(ix, NOT_ALIASES) || self.word(ix, "OR") {
                return None;
            }
            let first = self.name(ix)?;
            let (schema, name) = match self.punct(ix + 1, b'.') {
                true => {
                    let name = self.name(ix + 2)?;
                    ix += 3;
                    (Some(first), name)
                }
                false => {
                    ix += 1;
                    (None, first)
                }
            };
            // A table-valued function's call.
            if calls && self.punct(ix, b'(') {
                ix = self.after_parens(ix);
            } else {
                found = Some(RelationRef {
                    schema,
                    name,
                    alias: None,
                });
            }
        }
        let alias = match self.word(ix, "AS") {
            true => {
                ix += 1;
                self.name(ix)
            }
            false => (!self.is_any(ix, NOT_ALIASES))
                .then(|| self.name(ix))
                .flatten(),
        };
        if alias.is_some() {
            ix += 1;
        }
        let found = found.map(|relation| RelationRef { alias, ..relation });
        Some((found, ix))
    }

    /// The token after the `)` matching the `(` at token `open`.
    fn after_parens(&self, open: usize) -> usize {
        let mut depth = 0usize;
        for ix in open..self.tokens.len() {
            if self.punct(ix, b'(') {
                depth += 1;
            } else if self.punct(ix, b')') {
                depth -= 1;
                if depth == 0 {
                    return ix + 1;
                }
            }
        }
        self.tokens.len()
    }
}

/// `name` as SQL text names it: bare when it's a plain identifier that
/// isn't an SQLite keyword, else double-quoted, `"` doubled.
pub fn identifier(name: &str) -> Cow<'_, str> {
    let mut chars = name.chars();
    let plain = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !is_keyword(name);
    match plain {
        true => Cow::Borrowed(name),
        false => Cow::Owned(format!("\"{}\"", name.replace('"', "\"\""))),
    }
}

/// Whether `word` is one of SQLite's keywords, in any case.
fn is_keyword(word: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "ABORT",
        "ACTION",
        "ADD",
        "AFTER",
        "ALL",
        "ALTER",
        "ALWAYS",
        "ANALYZE",
        "AND",
        "AS",
        "ASC",
        "ATTACH",
        "AUTOINCREMENT",
        "BEFORE",
        "BEGIN",
        "BETWEEN",
        "BY",
        "CASCADE",
        "CASE",
        "CAST",
        "CHECK",
        "COLLATE",
        "COLUMN",
        "COMMIT",
        "CONFLICT",
        "CONSTRAINT",
        "CREATE",
        "CROSS",
        "CURRENT",
        "CURRENT_DATE",
        "CURRENT_TIME",
        "CURRENT_TIMESTAMP",
        "DATABASE",
        "DEFAULT",
        "DEFERRABLE",
        "DEFERRED",
        "DELETE",
        "DESC",
        "DETACH",
        "DISTINCT",
        "DO",
        "DROP",
        "EACH",
        "ELSE",
        "END",
        "ESCAPE",
        "EXCEPT",
        "EXCLUDE",
        "EXCLUSIVE",
        "EXISTS",
        "EXPLAIN",
        "FAIL",
        "FILTER",
        "FIRST",
        "FOLLOWING",
        "FOR",
        "FOREIGN",
        "FROM",
        "FULL",
        "GENERATED",
        "GLOB",
        "GROUP",
        "GROUPS",
        "HAVING",
        "IF",
        "IGNORE",
        "IMMEDIATE",
        "IN",
        "INDEX",
        "INDEXED",
        "INITIALLY",
        "INNER",
        "INSERT",
        "INSTEAD",
        "INTERSECT",
        "INTO",
        "IS",
        "ISNULL",
        "JOIN",
        "KEY",
        "LAST",
        "LEFT",
        "LIKE",
        "LIMIT",
        "MATCH",
        "MATERIALIZED",
        "NATURAL",
        "NO",
        "NOT",
        "NOTHING",
        "NOTNULL",
        "NULL",
        "NULLS",
        "OF",
        "OFFSET",
        "ON",
        "OR",
        "ORDER",
        "OTHERS",
        "OUTER",
        "OVER",
        "PARTITION",
        "PLAN",
        "PRAGMA",
        "PRECEDING",
        "PRIMARY",
        "QUERY",
        "RAISE",
        "RANGE",
        "RECURSIVE",
        "REFERENCES",
        "REGEXP",
        "REINDEX",
        "RELEASE",
        "RENAME",
        "REPLACE",
        "RESTRICT",
        "RETURNING",
        "RIGHT",
        "ROLLBACK",
        "ROW",
        "ROWS",
        "SAVEPOINT",
        "SELECT",
        "SET",
        "TABLE",
        "TEMP",
        "TEMPORARY",
        "THEN",
        "TIES",
        "TO",
        "TRANSACTION",
        "TRIGGER",
        "UNBOUNDED",
        "UNION",
        "UNIQUE",
        "UPDATE",
        "USING",
        "VACUUM",
        "VALUES",
        "VIEW",
        "VIRTUAL",
        "WHEN",
        "WHERE",
        "WINDOW",
        "WITH",
        "WITHOUT",
    ];
    KEYWORDS.iter().any(|kw| kw.eq_ignore_ascii_case(word))
}
