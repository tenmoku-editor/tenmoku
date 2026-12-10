//! SQL text split into statements, by a small lexical scanner.
//!
//! The scanner knows literals, comments, Postgres dollar quotes and SQLite
//! trigger bodies, which is what it takes to find the `;`s that end
//! statements. It doesn't parse: anything else is a word or a single byte.

use std::borrow::Cow;
use std::ops::Range;

/// The SQL dialect whose lexical rules apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// `` `…` `` and `[…]` quote identifiers; `CREATE TRIGGER … BEGIN … END;`
    /// is one statement.
    Sqlite,
    /// `$tag$…$tag$` quotes, `/* */` nests, `E'…'` takes backslash escapes.
    Postgres,
    /// `` `…` `` quotes identifiers, `'…'` and `"…"` take backslash escapes,
    /// `#` starts a comment and `--` does only before a space.
    Mysql,
}

/// One statement in a text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Statement {
    /// From the statement's first byte that isn't whitespace or a comment
    /// through its terminating `;`, or to the text's end when nothing
    /// terminates it.
    pub range: Range<usize>,
}

impl Statement {
    /// The statement's text in `text`, the text it was found in.
    pub fn text<'a>(&self, text: &'a str) -> &'a str {
        &text[self.range.clone()]
    }
}

/// The statements in `text`, in order. A statement holding only whitespace
/// and comments (or nothing, as in `;;`) is dropped.
pub fn statements(text: &str, dialect: Dialect) -> Vec<Statement> {
    let mut out = Vec::new();
    let mut start = None;
    let mut trigger = Trigger::Start;
    for token in Lexer::new(text, dialect) {
        let semicolon = token.is_punct(text, b';');
        if semicolon && start.is_none() {
            continue;
        }
        let begin = *start.get_or_insert(token.range.start);
        if semicolon {
            if trigger.semicolon() {
                out.push(Statement {
                    range: begin..token.range.end,
                });
                start = None;
                trigger = Trigger::Start;
            }
        } else if dialect == Dialect::Sqlite {
            let word = (token.kind == TokenKind::Word).then(|| &text[token.range]);
            trigger.token(word);
        }
    }
    if let Some(begin) = start {
        out.push(Statement {
            range: begin..text.len(),
        });
    }
    out
}

/// The statement at a caret at `offset`: the one whose range holds it, else
/// the one whose `;` is earlier on the same line with only whitespace or a
/// comment between (a caret just past the `;`), else `None`.
pub fn statement_at(text: &str, offset: usize, dialect: Dialect) -> Option<Statement> {
    let all = statements(text, dialect);
    let holding = all.iter().find(|s| {
        s.range.contains(&offset) || (offset == s.range.end && s.range.end == text.len())
    });
    if let Some(s) = holding {
        return Some(s.clone());
    }
    let before = all.into_iter().rev().find(|s| s.range.end <= offset)?;
    let same_line = !text.get(before.range.end..offset)?.contains('\n');
    // Lexed to the text's end, not to the caret, so a caret between a
    // comment's `--` or `/*` still sees the comment.
    let next = Lexer::new(&text[before.range.end..], dialect)
        .next()
        .map_or(text.len(), |t| before.range.end + t.range.start);
    (same_line && next >= offset).then_some(before)
}

/// The statements a selection of `range` in `text` overlaps, each cut to the
/// selection, as a selection runs: one inside a statement gives just the
/// selected part. Whitespace at a cut part's ends is trimmed and a part left
/// empty is dropped.
pub fn statements_in(text: &str, range: Range<usize>, dialect: Dialect) -> Vec<Statement> {
    statements(text, dialect)
        .into_iter()
        .filter_map(|s| {
            let start = s.range.start.max(range.start);
            let end = s.range.end.min(range.end);
            let part = text.get(start..end)?;
            let trimmed = part.trim_start();
            let start = start + (part.len() - trimmed.len());
            let end = start + trimmed.trim_end().len();
            (start < end).then_some(Statement { range: start..end })
        })
        .collect()
}

/// Where a statement is in recognizing a SQLite `[EXPLAIN] CREATE
/// [TEMP|TEMPORARY] TRIGGER`, whose `BEGIN … END` body holds `;`s that don't
/// end it. As SQLite's own `sqlite3_complete` does, a trigger ends at `;`,
/// `END`, `;` in a row: no other `END` follows a `;`, so a `CASE … END` or a
/// name such as `begin` or `end` can't end it early or keep it open.
#[derive(Clone, Copy)]
enum Trigger {
    /// No word yet.
    Start,
    /// `EXPLAIN`: `CREATE` may follow.
    Explain,
    /// `CREATE`, maybe `TEMP`: `TRIGGER` may follow.
    Create,
    /// Not a trigger.
    No,
    /// In a trigger.
    Body,
    /// In a trigger, just past a `;`.
    Semi,
    /// In a trigger, just past `;` and `END`: a `;` ends it.
    End,
}

impl Trigger {
    /// Steps past a token other than `;`, `word` when it is a word.
    fn token(&mut self, word: Option<&str>) {
        let is = |kw: &str| word.is_some_and(|w| w.eq_ignore_ascii_case(kw));
        *self = match *self {
            Trigger::Start if is("EXPLAIN") => Trigger::Explain,
            Trigger::Start | Trigger::Explain if is("CREATE") => Trigger::Create,
            Trigger::Create if is("TEMP") || is("TEMPORARY") => Trigger::Create,
            Trigger::Create if is("TRIGGER") => Trigger::Body,
            Trigger::Semi if is("END") => Trigger::End,
            Trigger::Body | Trigger::Semi | Trigger::End => Trigger::Body,
            _ => Trigger::No,
        };
    }

    /// Steps past a `;`, and says whether it ends the statement.
    fn semicolon(&mut self) -> bool {
        match *self {
            Trigger::Body | Trigger::Semi => {
                *self = Trigger::Semi;
                false
            }
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A keyword, identifier or number.
    Word,
    /// A string, quoted identifier or dollar-quoted body.
    Quoted,
    /// A bind parameter (`:name`, `@name`, `$name`, `$1`): never a keyword.
    Parameter,
    /// Any other single byte.
    Punct,
}

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) range: Range<usize>,
}

impl Token {
    pub(crate) fn is_punct(&self, text: &str, byte: u8) -> bool {
        self.kind == TokenKind::Punct && text.as_bytes()[self.range.start] == byte
    }

    /// Whether this is the word `keyword`, in any case.
    pub(crate) fn is_word(&self, text: &str, keyword: &str) -> bool {
        self.kind == TokenKind::Word && text[self.range.clone()].eq_ignore_ascii_case(keyword)
    }

    /// The name this word or quoted identifier stands for: `"a""b"`,
    /// `` `a` ``, `[a]` and `'a'` unquoted, a word as it is. `None` for
    /// anything else.
    pub(crate) fn name<'a>(&self, text: &'a str) -> Option<Cow<'a, str>> {
        let token = &text[self.range.clone()];
        match self.kind {
            TokenKind::Word => Some(Cow::Borrowed(token)),
            TokenKind::Quoted => {
                let quote = token.chars().next()?;
                let close = if quote == '[' { ']' } else { quote };
                if !matches!(quote, '"' | '`' | '\'' | '[') {
                    return None;
                }
                let inner = token.strip_prefix(quote)?.strip_suffix(close)?;
                Some(if quote == '[' {
                    Cow::Borrowed(inner)
                } else {
                    Cow::Owned(inner.replace(&format!("{quote}{quote}"), &quote.to_string()))
                })
            }
            _ => None,
        }
    }
}

/// The tokens of SQL text, whitespace and comments skipped. A literal or
/// comment left open runs to the text's end.
pub(crate) struct Lexer<'a> {
    text: &'a str,
    pos: usize,
    dialect: Dialect,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(text: &'a str, dialect: Dialect) -> Self {
        Self {
            text,
            pos: 0,
            dialect,
        }
    }

    fn byte(&self, i: usize) -> Option<u8> {
        self.text.as_bytes().get(i).copied()
    }

    fn skip_trivia(&mut self) {
        loop {
            let i = self.pos;
            self.pos = match self.byte(i) {
                Some(b) if b.is_ascii_whitespace() => i + 1,
                Some(b'-') if self.byte(i + 1) == Some(b'-') && self.dash_comment(i) => {
                    self.line_end(i)
                }
                Some(b'#') if self.dialect == Dialect::Mysql => self.line_end(i),
                Some(b'/') if self.byte(i + 1) == Some(b'*') => self.block_comment_end(i),
                _ => return,
            };
        }
    }

    /// Whether `--` at `i` starts a comment: MySQL wants whitespace after it.
    fn dash_comment(&self, i: usize) -> bool {
        self.dialect != Dialect::Mysql
            || self
                .byte(i + 2)
                .is_none_or(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    }

    fn line_end(&self, i: usize) -> usize {
        self.text[i..]
            .find('\n')
            .map_or(self.text.len(), |n| i + n + 1)
    }

    fn block_comment_end(&self, i: usize) -> usize {
        let mut depth = 1;
        let mut j = i + 2;
        while j < self.text.len() {
            match (self.byte(j), self.byte(j + 1)) {
                (Some(b'*'), Some(b'/')) => {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        return j;
                    }
                }
                (Some(b'/'), Some(b'*')) if self.dialect == Dialect::Postgres => {
                    depth += 1;
                    j += 2;
                }
                _ => j += 1,
            }
        }
        self.text.len()
    }

    /// The end of a literal opened by `quote` at `i`, where a doubled quote
    /// stands for itself and, with `backslash`, `\` escapes the next byte.
    fn quoted_end(&self, i: usize, quote: u8, backslash: bool) -> usize {
        let mut j = i + 1;
        loop {
            match self.byte(j) {
                None => return self.text.len(),
                Some(b'\\') if backslash => j += 2,
                Some(b) if b == quote => {
                    if self.byte(j + 1) == Some(quote) {
                        j += 2;
                    } else {
                        return j + 1;
                    }
                }
                Some(_) => j += 1,
            }
        }
    }

    /// The end of a bind parameter at `i`, or `None` when there's none. SQLite
    /// has `:name`, `@name` and `$name`, where a name may hold `$` and `::`
    /// and end in `(…)` (Tcl's syntax, as in `$a::b$(c;d)`); Postgres has
    /// `$1`; MySQL has `@name` and `@@name`.
    fn parameter_end(&self, i: usize) -> Option<usize> {
        let sqlite = self.dialect == Dialect::Sqlite;
        let mut j = i + 1;
        match (self.dialect, self.byte(i)?) {
            (Dialect::Sqlite, b':' | b'@' | b'$') => {}
            (Dialect::Postgres, b'$') if self.byte(j).is_some_and(|b| b.is_ascii_digit()) => {}
            (Dialect::Mysql, b'@') => {
                if self.byte(j) == Some(b'@') {
                    j += 1;
                }
            }
            _ => return None,
        }
        let postgres = self.dialect == Dialect::Postgres;
        let name = j;
        loop {
            match self.byte(j) {
                Some(b) if postgres && b.is_ascii_digit() => j += 1,
                Some(b) if !postgres && is_word_byte(b) => j += 1,
                Some(b':') if sqlite && j > name && self.byte(j + 1) == Some(b':') => j += 2,
                Some(b'(') if sqlite && j > name => {
                    let mut k = j + 1;
                    while self
                        .byte(k)
                        .is_some_and(|b| b != b')' && !b.is_ascii_whitespace())
                    {
                        k += 1;
                    }
                    if self.byte(k) == Some(b')') {
                        j = k + 1;
                    }
                    break;
                }
                _ => break,
            }
        }
        (j > name).then_some(j)
    }

    /// The end of a Postgres `$tag$…$tag$` at `i`, or `None` when the `$`
    /// there doesn't open one (as in the parameter `$1`).
    fn dollar_quote_end(&self, i: usize) -> Option<usize> {
        let mut j = i + 1;
        if self
            .byte(j)
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || b >= 0x80)
        {
            while self.byte(j).is_some_and(|b| is_word_byte(b) && b != b'$') {
                j += 1;
            }
        }
        if self.byte(j) != Some(b'$') {
            return None;
        }
        let tag = &self.text[i..=j];
        let body = j + 1;
        Some(
            self.text[body..]
                .find(tag)
                .map_or(self.text.len(), |n| body + n + tag.len()),
        )
    }
}

impl Iterator for Lexer<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        self.skip_trivia();
        let start = self.pos;
        let first = self.byte(start)?;
        let mysql = self.dialect == Dialect::Mysql;
        let parameter = self.parameter_end(start);
        let (kind, end) = match (first, parameter) {
            (_, Some(end)) => (TokenKind::Parameter, end),
            (b'\'', _) => (TokenKind::Quoted, self.quoted_end(start, b'\'', mysql)),
            (b'"', _) => (TokenKind::Quoted, self.quoted_end(start, b'"', mysql)),
            (b'`', _) if self.dialect != Dialect::Postgres => {
                (TokenKind::Quoted, self.quoted_end(start, b'`', false))
            }
            (b'[', _) if self.dialect == Dialect::Sqlite => {
                let end = self.text[start..]
                    .find(']')
                    .map_or(self.text.len(), |n| start + n + 1);
                (TokenKind::Quoted, end)
            }
            (b'$', _) if self.dialect == Dialect::Postgres => match self.dollar_quote_end(start) {
                Some(end) => (TokenKind::Quoted, end),
                None => (TokenKind::Punct, start + 1),
            },
            (b, _) if is_word_byte(b) && b != b'$' => {
                let mut end = start + 1;
                while self.byte(end).is_some_and(is_word_byte) {
                    end += 1;
                }
                let e_string = self.dialect == Dialect::Postgres
                    && end == start + 1
                    && first.eq_ignore_ascii_case(&b'e')
                    && self.byte(end) == Some(b'\'');
                if e_string {
                    (TokenKind::Quoted, self.quoted_end(end, b'\'', true))
                } else {
                    (TokenKind::Word, end)
                }
            }
            _ => (TokenKind::Punct, start + 1),
        };
        self.pos = end.min(self.text.len());
        Some(Token {
            kind,
            range: start..self.pos,
        })
    }
}

/// A byte of a word: ASCII letters, digits, `_` and `$`, and any byte of a
/// non-ASCII character, so a word never splits a character.
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}
