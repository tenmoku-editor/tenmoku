//! The abbreviation before the caret, found as Emmet's
//! extract-abbreviation finds it: backwards from the caret over
//! abbreviation characters, keeping whatever is inside balanced brackets,
//! up to whitespace, another character or a `>` that ends an HTML tag.

use crate::{Extracted, Syntax};

pub(crate) fn extract(line: &str, syntax: Syntax) -> Option<Extracted> {
    let markup = syntax != Syntax::Css;
    let bytes = line.as_bytes();
    let escaped = escapes(bytes);
    let end = bytes.len();
    let mut pos = end;
    // The closing brackets passed and not yet matched, and how many of
    // them are `]` or `}`, inside which anything goes.
    let mut stack: Vec<u8> = Vec::new();
    let mut square = 0usize;
    let mut curly = 0usize;
    while pos > 0 {
        let at = pos - 1;
        let ch = bytes[at];
        if escaped[at] {
            // `\}`, `\"`, `\>`: a literal character, with its backslash.
            pos -= 2;
            continue;
        }
        if curly > 0 && ch != b'{' {
            // Text: only braces count, as quotes there are literal.
            if ch == b'}' {
                stack.push(ch);
                curly += 1;
            }
            pos -= 1;
            continue;
        }
        if square > 0
            && matches!(ch, b'"' | b'\'')
            && bytes.get(at + 1).is_none_or(|&b| b == b']' || is_space(b))
        {
            // A quoted value ends before a space or `]`: back over it,
            // brackets and all, to the quote that opens it after `=`, `[`
            // or a space. An apostrophe elsewhere (`[title=it's]`) is
            // just a character.
            let open = (0..at).rev().find(|&i| {
                bytes[i] == ch
                    && !escaped[i]
                    && i.checked_sub(1)
                        .is_some_and(|p| matches!(bytes[p], b'=' | b'[') || is_space(bytes[p]))
            })?;
            pos = open;
            continue;
        }
        if is_close(ch, markup) {
            stack.push(ch);
            match ch {
                b']' => square += 1,
                b'}' => curly += 1,
                _ => {}
            }
        } else if is_open(ch, markup) {
            let Some(top) = stack.pop() else {
                // A `(` closing nothing is text before the abbreviation, as
                // JSX's `return (ul>li`; a `[` or `{` is one unfinished.
                if ch == b'(' {
                    break;
                }
                return None;
            };
            match top {
                b']' => square -= 1,
                b'}' => curly -= 1,
                _ => {}
            }
            if top != pair(ch) {
                return None;
            }
        } else if square > 0 {
            // Attribute values keep their spaces.
            pos -= 1;
            continue;
        } else if ends_tag(bytes, pos) || !is_abbreviation(ch) {
            break;
        }
        pos -= 1;
    }
    if !stack.is_empty() || pos == end {
        return None;
    }
    let found = line[pos..].trim_start_matches(['*', '+', '>', '^']);
    if found.is_empty() || !quotes_close(found.as_bytes()) {
        return None;
    }
    Some(Extracted {
        start: end - found.len(),
        abbreviation: found.to_string(),
    })
}

/// Whether every quoted attribute value in `abbreviation` closes, read
/// forwards as the parser reads it: a quote opens a value after `=`, `[`
/// or a space inside `[ ]`, and text in `{ }` is skipped.
fn quotes_close(abbreviation: &[u8]) -> bool {
    let mut square = 0usize;
    let mut curly = 0usize;
    let mut i = 0;
    while i < abbreviation.len() {
        let ch = abbreviation[i];
        match ch {
            b'\\' => i += 1,
            b'{' => curly += 1,
            b'}' => curly = curly.saturating_sub(1),
            _ if curly > 0 => {}
            b'[' => square += 1,
            b']' => square = square.saturating_sub(1),
            b'"' | b'\''
                if square > 0
                    && i.checked_sub(1).is_some_and(|p| {
                        matches!(abbreviation[p], b'=' | b'[') || is_space(abbreviation[p])
                    }) =>
            {
                i += 1;
                loop {
                    match abbreviation.get(i) {
                        None => return false,
                        Some(b'\\') => i += 2,
                        Some(&b) if b == ch => break,
                        Some(_) => i += 1,
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    true
}

/// Which bytes a `\` escapes, read forwards so a run of backslashes is
/// read once.
fn escapes(bytes: &[u8]) -> Vec<bool> {
    let mut escaped = vec![false; bytes.len()];
    let mut after_backslash = false;
    for (i, &b) in bytes.iter().enumerate() {
        if after_backslash {
            escaped[i] = true;
            after_backslash = false;
        } else {
            after_backslash = b == b'\\';
        }
    }
    escaped
}

fn is_abbreviation(ch: u8) -> bool {
    ch.is_ascii_alphanumeric() || b"#.*:$-_!@%^+>/".contains(&ch)
}

fn is_open(ch: u8, markup: bool) -> bool {
    ch == b'(' || (markup && (ch == b'[' || ch == b'{'))
}

fn is_close(ch: u8, markup: bool) -> bool {
    ch == b')' || (markup && (ch == b']' || ch == b'}'))
}

fn pair(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        _ => b'}',
    }
}

/// Whether the `>` before `pos` closes an HTML tag (`<div>`, `</p>`,
/// `<a href="x">`, `<br/>`), read backwards.
fn ends_tag(bytes: &[u8], pos: usize) -> bool {
    let mut s = Back { bytes, pos };
    if !s.eat(|b| b == b'>') {
        return false;
    }
    s.eat(|b| b == b'/');
    while s.pos > 0 {
        s.eat_while(is_space);
        if s.eat_while(is_ident) {
            if s.eat(|b| b == b'/') {
                return s.eat(|b| b == b'<');
            }
            if s.eat(|b| b == b'<') {
                return true;
            }
            if s.eat(is_space) {
                continue;
            }
            if s.eat(|b| b == b'=') {
                if s.eat_while(is_ident) {
                    continue;
                }
                return false;
            }
            return s.unquoted_attribute();
        }
        if s.quoted_attribute() || s.unquoted_attribute() {
            continue;
        }
        return false;
    }
    false
}

/// A backwards reader: `pos` is just after the next byte read.
struct Back<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Back<'_> {
    fn peek(&self) -> Option<u8> {
        self.pos.checked_sub(1).map(|at| self.bytes[at])
    }

    fn eat(&mut self, f: impl Fn(u8) -> bool) -> bool {
        let found = self.peek().is_some_and(f);
        if found {
            self.pos -= 1;
        }
        found
    }

    fn eat_while(&mut self, f: impl Fn(u8) -> bool) -> bool {
        let start = self.pos;
        while self.eat(&f) {}
        self.pos != start
    }

    /// `name="value"` or `name='value'`.
    fn quoted_attribute(&mut self) -> bool {
        let start = self.pos;
        if let Some(quote @ (b'"' | b'\'')) = self.peek() {
            self.pos -= 1;
            while self.pos > 0 {
                let ch = self.bytes[self.pos - 1];
                self.pos -= 1;
                if ch == quote && self.peek() != Some(b'\\') {
                    if self.eat(|b| b == b'=') && self.eat_while(is_ident) {
                        return true;
                    }
                    break;
                }
            }
        }
        self.pos = start;
        false
    }

    /// `name=value`; the value stops at a tag's `<` or `>`, so a row of
    /// `>`s isn't read back over and over.
    fn unquoted_attribute(&mut self) -> bool {
        let start = self.pos;
        self.eat_while(|b| !matches!(b, b'=' | b'"' | b'\'' | b'<' | b'>') && !is_space(b));
        if self.pos != start && self.eat(|b| b == b'=') && self.eat_while(is_ident) {
            return true;
        }
        self.pos = start;
        false
    }
}

fn is_space(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// A tag or attribute name's characters, JSX's `Foo.Bar` included.
fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.')
}
