//! What a statement does, read from its leading keywords.

use std::borrow::Cow;
use std::iter::Peekable;
use std::str::Chars;

use crate::statements::{Dialect, Lexer, Token, TokenKind};

/// What running a statement does.
///
/// [`Effect::Unknown`] is a statement this doesn't recognize. Callers treat it
/// as a write: it isn't read-only, so a read-only connection refuses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Effect {
    /// Reads data: `SELECT`, `VALUES`, `EXPLAIN`, `SHOW`, a `PRAGMA` query.
    Read,
    /// Changes rows or the database file: `INSERT`, `UPDATE … WHERE`,
    /// `VACUUM`, a `PRAGMA` setting.
    Write,
    /// Changes the schema without dropping anything: `CREATE`, `ALTER`,
    /// `ATTACH`, `DETACH`.
    Schema,
    /// Can lose data in bulk.
    Destructive(Destructive),
    /// Begins or ends a transaction or savepoint.
    Transaction,
    /// Not recognized; treat it as a write.
    Unknown,
}

impl Effect {
    /// Whether the statement leaves the database as it was: true for
    /// [`Effect::Read`] and [`Effect::Transaction`] only.
    pub fn is_read_only(self) -> bool {
        matches!(self, Effect::Read | Effect::Transaction)
    }

    /// The worse of `self` and `other`, the one that matters more.
    fn worse(self, other: Effect) -> Effect {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }

    fn severity(self) -> u8 {
        match self {
            Effect::Read | Effect::Transaction => 0,
            Effect::Write => 1,
            Effect::Unknown => 2,
            Effect::Schema => 3,
            Effect::Destructive(_) => 4,
        }
    }
}

/// Why a statement is [`Effect::Destructive`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destructive {
    /// `DROP`.
    Drop,
    /// `TRUNCATE`.
    Truncate,
    /// `ALTER … DROP`.
    AlterDrop,
    /// `DELETE` with no top-level `WHERE`.
    DeleteWithoutWhere,
    /// `UPDATE` with no top-level `WHERE`.
    UpdateWithoutWhere,
}

/// What `statement`, one statement's text, does. It reads the first keyword
/// after comments; a leading `WITH … AS (…)` is skipped to the statement it
/// heads.
///
/// Beyond the leading keyword: an `UPDATE` or `DELETE` with no `WHERE` outside
/// parentheses is destructive; a Postgres `WITH` query that changes rows
/// (`WITH d AS (DELETE …) SELECT …`) counts as its worst part; `SELECT … INTO`
/// writes; and `EXPLAIN ANALYZE`, which runs its statement outside SQLite, has
/// that statement's effect.
pub fn effect(statement: &str, dialect: Dialect) -> Effect {
    let mut tokens: Vec<Token> = Lexer::new(statement, dialect).collect();
    while tokens.last().is_some_and(|t| t.is_punct(statement, b';')) {
        tokens.pop();
    }
    Classifier {
        text: statement,
        dialect,
    }
    .classify(&tokens)
}

/// What kind of statement `statement`, one statement's text, is, as a user
/// would name it: its leading keyword, uppercased, with what it acts on for
/// `CREATE`, `ALTER` and `DROP` (`DROP TABLE`). For a `WITH` query, the
/// `DELETE`, `UPDATE`, `INSERT` or `REPLACE` it heads, if one. Empty when
/// there's no word to name.
pub fn kind(statement: &str, dialect: Dialect) -> String {
    let mut depth = 0usize;
    // The words outside parentheses.
    let mut words = Lexer::new(statement, dialect).filter_map(|token| {
        if token.is_punct(statement, b'(') {
            depth += 1;
        } else if token.is_punct(statement, b')') {
            depth = depth.saturating_sub(1);
        }
        (depth == 0 && token.kind == TokenKind::Word)
            .then(|| statement[token.range].to_ascii_uppercase())
    });
    let mut verb = words.next().unwrap_or_default();
    if verb == "WITH" {
        let headed =
            words.find(|word| matches!(&**word, "DELETE" | "UPDATE" | "INSERT" | "REPLACE"));
        verb = headed.unwrap_or(verb);
    }
    let object = matches!(&*verb, "CREATE" | "ALTER" | "DROP")
        .then(|| words.find(|word| !matches!(&**word, "TEMP" | "TEMPORARY" | "UNIQUE" | "VIRTUAL")))
        .flatten();
    match object {
        Some(object) => [verb, object].join(" "),
        None => verb,
    }
}

struct Classifier<'a> {
    text: &'a str,
    dialect: Dialect,
}

impl Classifier<'_> {
    fn classify(&self, tokens: &[Token]) -> Effect {
        let open = tokens
            .iter()
            .take_while(|t| t.is_punct(self.text, b'('))
            .count();
        let tokens = &tokens[open..];
        let Some(head) = tokens.first() else {
            return Effect::Unknown;
        };
        if head.kind != TokenKind::Word {
            return Effect::Unknown;
        }
        let rest = &tokens[1..];
        let word = self.text[head.range.clone()].to_ascii_uppercase();
        match word.as_str() {
            "SELECT" if self.top_level_word(rest, "INTO") => Effect::Write,
            "SELECT" | "VALUES" | "SHOW" => Effect::Read,
            "EXPLAIN" => self.explain(rest),
            "PRAGMA" => self.pragma(rest),
            "INSERT" | "REPLACE" | "MERGE" | "VACUUM" => Effect::Write,
            "UPDATE" if !self.top_level_word(rest, "WHERE") => {
                Effect::Destructive(Destructive::UpdateWithoutWhere)
            }
            "DELETE" if !self.top_level_word(rest, "WHERE") => {
                Effect::Destructive(Destructive::DeleteWithoutWhere)
            }
            "UPDATE" | "DELETE" => Effect::Write,
            "ALTER" if self.top_level_word(rest, "DROP") => {
                Effect::Destructive(Destructive::AlterDrop)
            }
            "CREATE" | "ALTER" | "ATTACH" | "DETACH" => Effect::Schema,
            "DROP" => Effect::Destructive(Destructive::Drop),
            "TRUNCATE" => Effect::Destructive(Destructive::Truncate),
            "BEGIN" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "END" | "ABORT" => {
                Effect::Transaction
            }
            "START"
                if rest
                    .first()
                    .is_some_and(|t| t.is_word(self.text, "TRANSACTION")) =>
            {
                Effect::Transaction
            }
            "WITH" => self.with(rest),
            _ => Effect::Unknown,
        }
    }

    /// `WITH [RECURSIVE] name [(columns)] AS [[NOT] MATERIALIZED] (query), …
    /// statement`: the headed statement's effect, or a query's when that is
    /// worse (Postgres lets one change rows).
    fn with(&self, tokens: &[Token]) -> Effect {
        let is_word = |i: usize, kw| tokens.get(i).is_some_and(|t| t.is_word(self.text, kw));
        let is_punct = |i: usize, b| tokens.get(i).is_some_and(|t| t.is_punct(self.text, b));
        let mut worst = Effect::Read;
        let mut i = usize::from(is_word(0, "RECURSIVE"));
        loop {
            // The name may be any word, even `materialized`.
            i += 1;
            if is_punct(i, b'(') {
                i = self.matching_close(tokens, i) + 1;
            }
            if !is_word(i, "AS") {
                return Effect::Unknown;
            }
            i += 1;
            if is_word(i, "NOT") {
                i += 1;
            }
            if is_word(i, "MATERIALIZED") {
                i += 1;
            }
            if !is_punct(i, b'(') {
                return Effect::Unknown;
            }
            let close = self.matching_close(tokens, i);
            worst = worst.worse(self.classify(tokens.get(i + 1..close).unwrap_or_default()));
            i = close + 1;
            if !is_punct(i, b',') {
                break;
            }
            i += 1;
        }
        worst.worse(self.classify(tokens.get(i..).unwrap_or_default()))
    }

    /// Outside SQLite, `EXPLAIN ANALYZE statement` and `EXPLAIN (ANALYZE …)
    /// statement` run the statement, unless the option's value turns it off.
    fn explain(&self, tokens: &[Token]) -> Effect {
        if self.dialect == Dialect::Sqlite {
            return Effect::Read;
        }
        let mut analyze = false;
        let mut i = 0;
        if tokens.first().is_some_and(|t| t.is_punct(self.text, b'(')) {
            let close = self.matching_close(tokens, 0);
            let options = tokens[1..close].split(|t| t.is_punct(self.text, b','));
            for option in options {
                if option
                    .first()
                    .is_some_and(|t| t.is_word(self.text, "ANALYZE"))
                {
                    analyze = !self.option_is_off(&option[1..]);
                }
            }
            i = (close + 1).min(tokens.len());
        }
        while let Some(token) = tokens.get(i) {
            if token.is_word(self.text, "ANALYZE") {
                analyze = true;
            } else if !token.is_word(self.text, "VERBOSE") {
                break;
            }
            i += 1;
        }
        if analyze {
            self.classify(&tokens[i..])
        } else {
            Effect::Read
        }
    }

    /// Whether an option's value turns it off, as Postgres reads a boolean
    /// option: the integer 0 (`0`, `-0`, `00`, `0x0`, `0_0`) or the string
    /// `false` or `off` in any spelling (a bare word, `'off'`, `"off"`,
    /// `E'\x6f\x66f'`, `$$off$$`). Anything else, or no value, leaves it on.
    fn option_is_off(&self, value: &[Token]) -> bool {
        let text = |t: &Token| &self.text[t.range.clone()];
        let off = |s: &str| s.eq_ignore_ascii_case("false") || s.eq_ignore_ascii_case("off");
        match value {
            [sign, number]
                if (sign.is_punct(self.text, b'-') || sign.is_punct(self.text, b'+'))
                    && number.kind == TokenKind::Word =>
            {
                integer(text(number)) == Some(0)
            }
            [word] if word.kind == TokenKind::Word => {
                integer(text(word)) == Some(0) || off(text(word))
            }
            [quoted] if quoted.kind == TokenKind::Quoted => postgres_string(text(quoted))
                .or_else(|| quoted.name(self.text))
                .is_some_and(|s| off(&s)),
            _ => false,
        }
    }

    /// `PRAGMA [schema.]name` and `PRAGMA [schema.]name(arg)` read, except a
    /// few that act when queried, and the form with an argument sets a
    /// setting unless the pragma takes an argument to look something up
    /// (`table_info(t)`). `PRAGMA name = value` sets it. A quoted name
    /// (`"table_info"`) counts as the name it quotes.
    fn pragma(&self, tokens: &[Token]) -> Effect {
        const ACTING: &[&str] = &[
            "optimize",
            "wal_checkpoint",
            "incremental_vacuum",
            "shrink_memory",
        ];
        const LOOKUPS: &[&str] = &[
            "table_info",
            "table_xinfo",
            "table_list",
            "index_info",
            "index_xinfo",
            "index_list",
            "foreign_key_list",
            "foreign_key_check",
            "integrity_check",
            "quick_check",
        ];
        let name_end = match tokens.get(1) {
            Some(dot) if dot.is_punct(self.text, b'.') => 3,
            _ => 1,
        };
        let Some(name) = tokens.get(name_end - 1) else {
            return Effect::Unknown;
        };
        let name = name.name(self.text);
        let is_one_of = |names: &[&str]| {
            name.as_ref()
                .is_some_and(|name| names.iter().any(|n| name.eq_ignore_ascii_case(n)))
        };
        if is_one_of(ACTING) {
            return Effect::Write;
        }
        match tokens.get(name_end) {
            None => Effect::Read,
            Some(t) if t.is_punct(self.text, b'(') && is_one_of(LOOKUPS) => Effect::Read,
            Some(_) => Effect::Write,
        }
    }

    /// Whether `keyword` is in `tokens` outside parentheses.
    fn top_level_word(&self, tokens: &[Token], keyword: &str) -> bool {
        let mut depth = 0usize;
        tokens.iter().any(|token| {
            if token.is_punct(self.text, b'(') {
                depth += 1;
            } else if token.is_punct(self.text, b')') {
                depth = depth.saturating_sub(1);
            }
            depth == 0 && token.is_word(self.text, keyword)
        })
    }

    /// The index of the `)` closing the `(` at `open`, or `tokens.len()`.
    fn matching_close(&self, tokens: &[Token], open: usize) -> usize {
        let mut depth = 0usize;
        for (i, token) in tokens.iter().enumerate().skip(open) {
            if token.is_punct(self.text, b'(') {
                depth += 1;
            } else if token.is_punct(self.text, b')') {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
        }
        tokens.len()
    }
}

/// A Postgres integer literal's value: decimal, `0x`, `0o` or `0b`, with `_`
/// between digits.
fn integer(word: &str) -> Option<u128> {
    let digits = word.replace('_', "");
    let prefix = digits.get(..2).map(str::to_ascii_lowercase);
    let (radix, digits) = match prefix.as_deref() {
        Some("0x") => (16, &digits[2..]),
        Some("0o") => (8, &digits[2..]),
        Some("0b") => (2, &digits[2..]),
        _ => (10, &digits[..]),
    };
    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    u128::from_str_radix(digits, radix).ok()
}

/// The text of a Postgres escape string (`E'…'`) or dollar-quoted string
/// (`$tag$…$tag$`), or `None` for any other token.
fn postgres_string(token: &str) -> Option<Cow<'_, str>> {
    if let Some(body) = token.strip_prefix(['E', 'e']) {
        let body = body.strip_prefix('\'')?.strip_suffix('\'')?;
        return Some(Cow::Owned(unescape(body)));
    }
    if !token.starts_with('$') {
        return None;
    }
    let tag = &token[..token[1..].find('$')? + 2];
    let body = token.strip_prefix(tag)?.strip_suffix(tag)?;
    Some(Cow::Borrowed(body))
}

/// An escape string's body with its escapes (`\n`, `\157`, `\x6f`,
/// `\u006f`, `''`) read.
fn unescape(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\'' => {
                chars.next_if_eq(&'\'');
                '\''
            }
            '\\' => match chars.next() {
                Some('b') => '\u{8}',
                Some('f') => '\u{c}',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(first @ '0'..='7') => {
                    let first = first.to_digit(8).unwrap_or(0);
                    code(&mut chars, first, 8, 2).unwrap_or('\u{fffd}')
                }
                Some('x') if chars.peek().is_some_and(char::is_ascii_hexdigit) => {
                    code(&mut chars, 0, 16, 2).unwrap_or('\u{fffd}')
                }
                Some('u') => code(&mut chars, 0, 16, 4).unwrap_or('\u{fffd}'),
                Some('U') => code(&mut chars, 0, 16, 8).unwrap_or('\u{fffd}'),
                Some(other) => other,
                None => break,
            },
            c => c,
        };
        out.push(c);
    }
    out
}

/// The character whose code is `start` followed by up to `max` more digits
/// in `radix` from `chars`.
fn code(chars: &mut Peekable<Chars<'_>>, start: u32, radix: u32, max: usize) -> Option<char> {
    let mut n = start;
    for _ in 0..max {
        let Some(digit) = chars.peek().and_then(|c| c.to_digit(radix)) else {
            break;
        };
        n = n.checked_mul(radix)?.checked_add(digit)?;
        chars.next();
    }
    char::from_u32(n)
}
