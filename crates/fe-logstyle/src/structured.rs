//! Structured lines (§2b): a JSON lexer (not a parser) and a logfmt
//! scanner, with the common keys' roles.

use crate::generic::{self, Scan};
use crate::{Head, Level, LineFacts, Span, names};

/// What a well-known key's value is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Role {
    Timestamp,
    Level,
    /// Left plain.
    Message,
    Source,
    Error,
    Id,
}

fn role(key: &[u8]) -> Option<Role> {
    Some(match key {
        b"ts" | b"time" | b"timestamp" | b"@timestamp" => Role::Timestamp,
        b"level" | b"lvl" | b"severity" | b"log.level" => Role::Level,
        b"msg" | b"message" => Role::Message,
        b"logger" | b"caller" => Role::Source,
        b"err" | b"error" => Role::Error,
        b"trace_id" | b"span_id" => Role::Id,
        _ => return None,
    })
}

/// The name a value with `role` is drawn in (`None` for plain), and the
/// level it sets. `text` is the value without quotes.
fn role_style(role: Role, text: &[u8]) -> (Option<&'static str>, Option<Level>) {
    match role {
        Role::Timestamp => (Some(names::TIMESTAMP), None),
        Role::Level => match Level::parse(text) {
            Some(level) => (Some(level.name()), Some(level)),
            None => (Some(names::STRING), None),
        },
        Role::Message => (None, None),
        Role::Source => (Some(names::SOURCE), None),
        Role::Error => (Some(names::LEVEL_ERROR), None),
        Role::Id => (Some(names::ID), None),
    }
}

fn push(out: &mut Vec<Span>, start: usize, end: usize, name: &'static str) {
    out.push(Span {
        range: start as u32..end as u32,
        name,
    });
}

/// The end of the string whose opening quote is at `at`: past its closing
/// quote, or `None` if the line ends first.
fn string_end(line: &[u8], at: usize) -> Option<usize> {
    let mut ix = at + 1;
    while ix < line.len() {
        match line[ix] {
            b'"' => return Some(ix + 1),
            b'\\' => ix += 2,
            _ => ix += 1,
        }
    }
    None
}

/// How far the JSON lexer got.
struct Lexed {
    /// Where lexing stopped: the line's end for a whole object, else the
    /// byte after the object or the token it couldn't read.
    end: usize,
    /// The line is one object, with nothing after it but whitespace.
    whole: bool,
    level: Option<Level>,
}

/// What the JSON lexer accepts next.
#[derive(Copy, Clone, PartialEq, Eq)]
enum Want {
    /// After `{`: a key or `}`.
    KeyOrClose,
    /// After `,` in an object.
    Key,
    /// After a key.
    Colon,
    /// After `[`: a value or `]`.
    ValueOrClose,
    /// After `:`, or `,` in an array.
    Value,
    /// After a value: `,` or the container's close.
    CommaOrClose,
}

/// The end of the JSON string whose opening quote is at `at`, past its
/// closing quote: `None` if the line ends first, or the string holds a
/// control byte or an escape JSON doesn't have.
fn json_string_end(line: &[u8], at: usize) -> Option<usize> {
    let mut ix = at + 1;
    while let Some(&b) = line.get(ix) {
        match b {
            b'"' => return Some(ix + 1),
            0..=0x1F => return None,
            b'\\' => match line.get(ix + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => ix += 2,
                b'u' => {
                    let hex = line.get(ix + 2..ix + 6)?;
                    if !hex.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    ix += 6;
                }
                _ => return None,
            },
            _ => ix += 1,
        }
    }
    None
}

/// The end of the JSON number at `at`:
/// `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`.
fn json_number_end(line: &[u8], at: usize) -> Option<usize> {
    let digits = |from: usize| {
        from + line[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut ix = at + usize::from(line[at] == b'-');
    match line.get(ix)? {
        b'0' => ix += 1,
        b'1'..=b'9' => ix = digits(ix),
        _ => return None,
    }
    if line.get(ix) == Some(&b'.') {
        let end = digits(ix + 1);
        if end == ix + 1 {
            return None;
        }
        ix = end;
    }
    if matches!(line.get(ix), Some(b'e' | b'E')) {
        ix += 1;
        if matches!(line.get(ix), Some(b'+' | b'-')) {
            ix += 1;
        }
        let end = digits(ix);
        if end == ix {
            return None;
        }
        ix = end;
    }
    Some(ix)
}

/// Lexes a line whose first non-blank byte is `{`, appending spans to `out`
/// (if given) up to where it stops. It follows JSON's grammar (matching
/// brackets, keys then `:` then values, `,` between, no trailing comma) but
/// builds nothing.
fn lex_json(line: &[u8], start: usize, mut out: Option<&mut Vec<Span>>) -> Lexed {
    let mut stack: Vec<u8> = Vec::new();
    let mut want = Want::Value;
    let mut role: Option<Role> = None;
    let mut level = None;
    let mut ix = start;
    let fail = |end, level| Lexed {
        end,
        whole: false,
        level,
    };
    loop {
        while ix < line.len() && line[ix].is_ascii_whitespace() {
            ix += 1;
        }
        let Some(&b) = line.get(ix) else {
            return fail(ix, level);
        };
        let value = matches!(want, Want::Value | Want::ValueOrClose);
        match b {
            b'{' | b'[' if value => {
                stack.push(b);
                role = None;
                want = if b == b'{' {
                    Want::KeyOrClose
                } else {
                    Want::ValueOrClose
                };
                ix += 1;
            }
            b'}' | b']' => {
                let open = if b == b'}' { b'{' } else { b'[' };
                let closes = match want {
                    Want::CommaOrClose => true,
                    Want::KeyOrClose => b == b'}',
                    Want::ValueOrClose => b == b']',
                    _ => false,
                };
                if !closes || stack.last() != Some(&open) {
                    return fail(ix, level);
                }
                stack.pop();
                ix += 1;
                want = Want::CommaOrClose;
                if stack.is_empty() {
                    let whole = line[ix..].iter().all(u8::is_ascii_whitespace);
                    return Lexed {
                        end: if whole { line.len() } else { ix },
                        whole,
                        level,
                    };
                }
            }
            b':' if want == Want::Colon => {
                want = Want::Value;
                ix += 1;
            }
            b',' if want == Want::CommaOrClose => {
                want = if stack.last() == Some(&b'{') {
                    Want::Key
                } else {
                    Want::Value
                };
                role = None;
                ix += 1;
            }
            b'"' if value || matches!(want, Want::Key | Want::KeyOrClose) => {
                let Some(end) = json_string_end(line, ix) else {
                    return fail(ix, level);
                };
                let name = if value {
                    want = Want::CommaOrClose;
                    match role.take() {
                        Some(r) => {
                            let (name, set) = role_style(r, &line[ix + 1..end - 1]);
                            level = level.or(set);
                            name
                        }
                        None => Some(names::STRING),
                    }
                } else {
                    want = Want::Colon;
                    role = if stack.len() == 1 {
                        self::role(&line[ix + 1..end - 1])
                    } else {
                        None
                    };
                    Some(names::KEY)
                };
                if let (Some(out), Some(name)) = (out.as_deref_mut(), name) {
                    push(out, ix, end, name);
                }
                ix = end;
            }
            b'-' | b'0'..=b'9' if value => {
                let Some(end) = json_number_end(line, ix) else {
                    return fail(ix, level);
                };
                let name = match role.take() {
                    Some(r) => role_style(r, &line[ix..end]).0,
                    None => Some(names::NUMBER),
                };
                if let (Some(out), Some(name)) = (out.as_deref_mut(), name) {
                    push(out, ix, end, name);
                }
                want = Want::CommaOrClose;
                ix = end;
            }
            b't' | b'f' | b'n' if value => {
                let end = ix
                    + line[ix..]
                        .iter()
                        .take_while(|b| b.is_ascii_lowercase())
                        .count();
                if !matches!(&line[ix..end], b"true" | b"false" | b"null") {
                    return fail(ix, level);
                }
                role = None;
                if let Some(out) = out.as_deref_mut() {
                    push(out, ix, end, names::LITERAL);
                }
                want = Want::CommaOrClose;
                ix = end;
            }
            _ => return fail(ix, level),
        }
    }
}

fn first_non_blank(line: &[u8]) -> Option<usize> {
    line.iter().position(|b| !b.is_ascii_whitespace())
}

/// Whether `line` is one JSON object, as the lexer reads it.
pub(crate) fn is_json_object(line: &[u8]) -> bool {
    first_non_blank(line)
        .filter(|ix| line[*ix] == b'{')
        .is_some_and(|ix| lex_json(line, ix, None).whole)
}

/// Styles a JSON line, or as much of it as lexes, and the rest generically.
pub(crate) fn style_json(line: &[u8], out: &mut Vec<Span>) -> LineFacts {
    let Some(start) = first_non_blank(line).filter(|ix| line[*ix] == b'{') else {
        return generic::style_line(line, out);
    };
    let lexed = lex_json(line, start, Some(out));
    if lexed.whole {
        return LineFacts {
            head: Head::Start,
            level: lexed.level,
        };
    }
    let scan = generic::style(&line[lexed.end..], lexed.end, out);
    LineFacts {
        head: generic::head(line, false),
        level: lexed.level.or(scan.level()),
    }
}

/// One `key=value` pair, in the line's bytes.
struct Pair {
    key: (usize, usize),
    value: (usize, usize),
    quoted: bool,
}

/// Calls `pair` for each logfmt pair of `line`, and returns how many there
/// were. A key is a run of bytes other than whitespace, `=` and `"` followed
/// by `=`; a value is bare to the next whitespace, or double-quoted with
/// escapes. Words that aren't pairs are skipped.
fn scan_logfmt(line: &[u8], mut pair: impl FnMut(Pair)) -> usize {
    let mut count = 0;
    let mut ix = 0;
    while ix < line.len() {
        if line[ix].is_ascii_whitespace() {
            ix += 1;
            continue;
        }
        let key_start = ix;
        while ix < line.len() && !matches!(line[ix], b'=' | b'"') && !line[ix].is_ascii_whitespace()
        {
            ix += 1;
        }
        if ix == key_start || line.get(ix) != Some(&b'=') {
            // Not a pair: skip the word, a quoted part whole.
            while ix < line.len() && !line[ix].is_ascii_whitespace() {
                ix = match line[ix] {
                    b'"' => string_end(line, ix).unwrap_or(line.len()),
                    _ => ix + 1,
                };
            }
            continue;
        }
        let key = (key_start, ix);
        ix += 1;
        let value_start = ix;
        let quoted = line.get(ix) == Some(&b'"');
        if quoted {
            let Some(end) = string_end(line, ix) else {
                break;
            };
            ix = end;
        } else {
            while ix < line.len() && !line[ix].is_ascii_whitespace() {
                ix += 1;
            }
        }
        count += 1;
        pair(Pair {
            key,
            value: (value_start, ix),
            quoted,
        });
    }
    count
}

/// How many logfmt pairs `line` has.
pub(crate) fn logfmt_pairs(line: &[u8]) -> usize {
    scan_logfmt(line, |_| {})
}

/// A line counts as logfmt with this many pairs (§3).
pub(crate) const LOGFMT_MIN_PAIRS: usize = 3;

/// Styles a logfmt line: keys, values by role, and the text between pairs
/// and role-less bare values with the generic pass.
pub(crate) fn style_logfmt(line: &[u8], out: &mut Vec<Span>) -> LineFacts {
    let mut gap_from = 0;
    let mut role_level = None;
    let mut first_level = None;
    let mut leading_timestamp = false;
    let mut note = |scan: Scan| {
        if first_level.is_none() {
            first_level = scan.first_level;
        }
        leading_timestamp |= scan.leading_timestamp;
    };
    let pairs = scan_logfmt(line, |pair| {
        let (key_start, key_end) = pair.key;
        let (value_start, value_end) = pair.value;
        note(generic::style(&line[gap_from..key_start], gap_from, out));
        gap_from = value_end;
        push(out, key_start, key_end, names::KEY);
        if value_start == value_end {
            return;
        }
        let text = if pair.quoted {
            &line[value_start + 1..value_end - 1]
        } else {
            &line[value_start..value_end]
        };
        match role(&line[key_start..key_end]) {
            Some(r) => {
                let (name, level) = role_style(r, text);
                role_level = role_level.or(level);
                if let Some(name) = name {
                    push(out, value_start, value_end, name);
                }
            }
            None if pair.quoted => push(out, value_start, value_end, names::STRING),
            None => note(generic::style(text, value_start, out)),
        }
    });
    note(generic::style(&line[gap_from..], gap_from, out));
    let scan = Scan {
        first_level,
        leading_timestamp,
    };
    let head = if pairs >= LOGFMT_MIN_PAIRS {
        Head::Start
    } else {
        generic::head(line, scan.leading_timestamp)
    };
    LineFacts {
        head,
        level: role_level.or(scan.level()),
    }
}
