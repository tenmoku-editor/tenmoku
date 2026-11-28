//! The `assert_eq!` or `assert_ne!` a test's output says failed.
//!
//! Rust 1.73 and later write:
//!
//! ```text
//! thread 'a::b' panicked at src/lib.rs:7:5:
//! assertion `left == right` failed: the message, when there is one
//!   left: [1, 2]
//!  right: [1, 3]
//! ```
//!
//! Earlier versions wrote the values in backticks, inside the quoted panic
//! message:
//!
//! ```text
//! thread 'a::b' panicked at 'assertion failed: `(left == right)`
//!   left: `[1, 2]`,
//!  right: `[1, 3]`: the message, when there is one', src/lib.rs:7:5
//! ```
//!
//! A value's `Debug` can span lines, and so can the message. The right value
//! runs to the end of the panic: the backtrace note, the next panic, or the
//! end of the output.
//!
//! A current message comes before the values and can hold their labels, so
//! with a message the values are at the last `right:` label of the panic and
//! the last `left:` label before it; without one, at the first of each. A
//! legacy message comes after the right value, and starts at the first
//! backtick, colon and space outside the value's quoted strings.

/// The comparison a failed assertion made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssertOp {
    /// `assert_eq!`: the values should have been equal.
    Eq,
    /// `assert_ne!`: the values should have differed.
    Ne,
}

impl AssertOp {
    /// The operator as the panic writes it: `==` or `!=`.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "==",
            Self::Ne => "!=",
        }
    }

    fn from_symbol(symbol: &str) -> Option<Self> {
        match symbol {
            "==" => Some(Self::Eq),
            "!=" => Some(Self::Ne),
            _ => None,
        }
    }
}

/// A failed `assert_eq!` or `assert_ne!` (or their `debug_` forms), read from
/// a failed test's output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assertion {
    /// Which assertion it was.
    pub op: AssertOp,
    /// The left value's `Debug`, as written (possibly several lines).
    pub left: String,
    /// The right value's `Debug`, as written.
    pub right: String,
    /// The assertion's own message, when it had one.
    pub message: Option<String>,
}

impl Assertion {
    /// The first failed `assert_eq!` or `assert_ne!` in `output`, in either
    /// form the module docs show; `None` when the test failed some other way
    /// (another panic, an `Err`, a crash).
    pub fn parse(output: &str) -> Option<Self> {
        line_starts(output).find_map(|at| {
            let line = &output[at..];
            if let Some(rest) = line.strip_prefix(CURRENT) {
                parse_current(rest)
            } else {
                // Legacy: `thread 'x' panicked at 'assertion failed: …`.
                let line_end = line.find('\n').unwrap_or(line.len());
                let start = line[..line_end].find(LEGACY)?;
                parse_legacy(&line[start + LEGACY.len()..])
            }
        })
    }
}

const CURRENT: &str = "assertion `left ";
const LEGACY: &str = "assertion failed: `(left ";
const LEFT: &str = "\n  left: ";
const RIGHT: &str = "\n right: ";
/// What comes between a legacy right value and the message.
const MESSAGE: &str = "`: ";

/// The byte offsets at which `text`'s lines start.
fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1))
}

/// `rest` follows `assertion \`left `.
fn parse_current(rest: &str) -> Option<Assertion> {
    let (symbol, rest) = rest.split_once(" right` failed")?;
    let op = AssertOp::from_symbol(symbol)?;
    // This panic ends after a `right:` label: a message before it can hold
    // what looks like an end.
    let values = rest.find(RIGHT)?;
    let rest = &rest[..values + panic_end(&rest[values..])];
    let (message, left, right) = if let Some(rest) = rest.strip_prefix(": ") {
        let (before, right) = rest.rsplit_once(RIGHT)?;
        let (message, left) = before.rsplit_once(LEFT)?;
        (Some(message), left, right)
    } else {
        let (left, right) = rest.strip_prefix(LEFT)?.split_once(RIGHT)?;
        (None, left, right)
    };
    Some(Assertion {
        op,
        left: left.to_owned(),
        right: right.to_owned(),
        message: message.map(str::to_owned),
    })
}

/// `rest` follows `assertion failed: \`(left `.
fn parse_legacy(rest: &str) -> Option<Assertion> {
    let (symbol, rest) = rest.split_once(" right)`")?;
    let op = AssertOp::from_symbol(symbol)?;
    let rest = rest.strip_prefix("\n  left: `")?;
    let (left, rest) = rest.split_once("`,\n right: `")?;
    // The panic message was quoted: it ends at `', src/lib.rs:7:5`.
    let end = legacy_location(rest).unwrap_or_else(|| panic_end(rest));
    let tail = &rest[..end];
    let (right, message) = match message_delimiter(tail) {
        Some(at) => (&tail[..at], Some(tail[at + MESSAGE.len()..].to_owned())),
        None => (tail.strip_suffix('`').unwrap_or(tail), None),
    };
    Some(Assertion {
        op,
        left: left.to_owned(),
        right: right.to_owned(),
        message,
    })
}

/// Where the [`MESSAGE`] delimiter after the legacy right value that starts
/// `text` is: the first one outside the `Debug` strings in the value. A value
/// whose quotes don't pair up (a hand-written `Debug`) can't be read that way:
/// the first one at all.
fn message_delimiter(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quoted = false;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if quoted => at += 1,
            b'"' => quoted = !quoted,
            b'\'' if !quoted => at += char_literal(&text[at..]).unwrap_or(1) - 1,
            b'`' if !quoted && bytes[at..].starts_with(MESSAGE.as_bytes()) => return Some(at),
            _ => {}
        }
        at += 1;
    }
    if quoted { text.find(MESSAGE) } else { None }
}

/// The length of the `char`'s `Debug` that starts `text` (`'a'`, `'"'`,
/// `'\u{1b}'`), if one does.
fn char_literal(text: &str) -> Option<usize> {
    let mut chars = text.strip_prefix('\'')?.char_indices();
    let (_, first) = chars.next()?;
    if first == '\\' {
        // The escaped character, which can be a quote, then up to the quote
        // that closes the literal (`\u{1b}` is the longest).
        chars.next()?;
        let (at, _) = chars.take(9).find(|&(_, c)| c == '\'')?;
        Some(at + 2)
    } else {
        let (at, close) = chars.next()?;
        (close == '\'').then_some(at + 2)
    }
}

/// Where the legacy quoted panic message in `text` ends: at the `', ` before
/// the location that ends its last line.
fn legacy_location(text: &str) -> Option<usize> {
    line_starts(text).find_map(|start| {
        let line = &text[start..];
        let line = &line[..line.find('\n').unwrap_or(line.len())];
        let quote = line.rfind("', ")?;
        is_location(&line[quote + 3..]).then_some(start + quote)
    })
}

/// Whether `text` is a panic location, `path:line:column`.
fn is_location(text: &str) -> bool {
    let mut parts = text.rsplitn(3, ':');
    let column = parts.next().unwrap_or_default();
    let line = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    !path.is_empty() && digits(line) && digits(column)
}

/// The length of the panic message that starts `text`: up to the backtrace
/// note, backtrace or next panic that follows it, or the end, less the line
/// endings before that.
fn panic_end(text: &str) -> usize {
    let end = line_starts(text)
        .skip(1)
        .find(|&at| {
            let line = &text[at..];
            line.starts_with("note: run with `RUST_BACKTRACE=")
                || line.starts_with("stack backtrace:")
                || line.starts_with("note: Some details are omitted")
                || is_panic_header(line.split('\n').next().unwrap_or_default())
        })
        .unwrap_or(text.len());
    text[..end].trim_end_matches(['\n', '\r']).len()
}

/// Whether `line` starts a panic's report: `thread 'a' panicked at …`, with
/// the thread's id before `panicked` in Rust 1.91 and later.
fn is_panic_header(line: &str) -> bool {
    line.starts_with("thread '")
        && (line.contains("' panicked at ") || line.contains(") panicked at "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations_are_recognised() {
        assert!(is_location("src/lib.rs:7:5"));
        assert!(is_location(r"C:\x\lib.rs:7:5"));
        assert!(!is_location("src/lib.rs:7"));
        assert!(!is_location("a message"));
    }

    #[test]
    fn panic_headers_are_recognised() {
        assert!(is_panic_header("thread 'a::b' panicked at src/lib.rs:1:1:"));
        assert!(is_panic_header(
            "thread 'a' (12) panicked at src/lib.rs:1:1:"
        ));
        assert!(is_panic_header(
            "thread '<unnamed>' panicked at 'x', a.rs:1:1"
        ));
        assert!(!is_panic_header("thread 'a' has overflowed its stack"));
        assert!(!is_panic_header("  thread 'a' panicked at a.rs:1:1:"));
    }

    #[test]
    fn char_literals_are_measured() {
        for literal in [
            "'a'",
            "'é'",
            r"'\''",
            r"'\\'",
            r"'\n'",
            r"'\u{10ffff}'",
            "'\"'",
        ] {
            assert_eq!(char_literal(literal), Some(literal.len()), "{literal}");
        }
        assert_eq!(char_literal("'a str>"), None);
        assert_eq!(char_literal("'"), None);
    }
}
