//! The generic pass (§2a): one multi-pattern regex over bytes, with ASCII
//! classes, earlier patterns winning at the same start.

use std::ops::Range;
use std::sync::OnceLock;

use regex_automata::meta::Regex;
use regex_automata::util::syntax;
use regex_automata::{Anchored, Input};

use crate::{Head, Level, LineFacts, Span, names};

/// A level word sets the line's level only if it starts in these bytes.
const LEVEL_WINDOW: usize = 64;

macro_rules! month {
    () => {
        "(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)"
    };
}

macro_rules! hex4 {
    () => {
        "[[:xdigit:]]{1,4}"
    };
}

macro_rules! ipv4 {
    () => {
        r"\d{1,3}(?:\.\d{1,3}){3}"
    };
}

/// An IPv6 address's part after `::`: groups ending in an IPv4 address, or
/// up to seven groups.
macro_rules! ipv6_tail {
    () => {
        concat!(
            "(?:(?:",
            hex4!(),
            ":){0,5}",
            ipv4!(),
            r"\b|",
            hex4!(),
            "(?::",
            hex4!(),
            r"){0,6}\b)"
        )
    };
}

/// Timestamps: ISO 8601 and RFC 3339 with `T` or a space; syslog; access
/// log; epoch seconds or milliseconds.
macro_rules! timestamp {
    () => {
        concat!(
            r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(?::\d{2}(?:[.,]\d+)?)?(?:Z|[+-]\d{2}:?\d{2})?",
            r"|\b",
            month!(),
            r" [ \d]\d \d{2}:\d{2}:\d{2}",
            r"|\b\d{2}/",
            month!(),
            r"/\d{4}:\d{2}:\d{2}:\d{2} [+-]\d{4}",
            r"|\b1\d{9}(?:\d{3})?(?:\.\d+)?\b",
        )
    };
}

/// Level words, whole, in any case.
macro_rules! level {
    () => {
        r"\b(?i:trace|debug|info|notice|warn|warning|error|err|fatal|crit|critical|severe|panic)\b"
    };
}

macro_rules! uuid {
    () => {
        r"\b[[:xdigit:]]{8}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{4}-[[:xdigit:]]{12}\b"
    };
}

/// A URL's scheme, of at most 16 bytes (`chrome-extension` is 16):
/// [`url_end`] then scans forward for where the URL ends, so no match runs
/// past it (a greedy match to the next space, trimmed back, made a line of
/// `http://a)` quadratic). The bound keeps a run of scheme bytes
/// (`a.1.a.1.…`) from holding every search open to the run's end, which was
/// quadratic too; each search now looks at most 19 bytes past its match for
/// a scheme that might start before it.
macro_rules! url {
    () => {
        r"\b[A-Za-z][A-Za-z0-9+.\-]{0,15}://"
    };
}

/// IPv4 with an optional port; IPv6 whole, with an IPv4 tail, or with `::`
/// (which alone, or with no groups before it, must not touch a word, so
/// `std::fmt` is no address).
macro_rules! ip {
    () => {
        concat!(
            r"\b",
            ipv4!(),
            r"(?::\d{1,5})?\b",
            r"|\b(?:",
            hex4!(),
            ":){6}",
            ipv4!(),
            r"\b",
            r"|\b",
            hex4!(),
            "(?::",
            hex4!(),
            r"){7}\b",
            r"|\b",
            hex4!(),
            "(?::",
            hex4!(),
            "){0,6}::",
            ipv6_tail!(),
            "?",
            r"|\B::(?:",
            ipv6_tail!(),
            r"|\B)",
        )
    };
}

/// Double- and single-quoted strings with escapes; a single quote inside a
/// word (`don't`) opens nothing. A string runs to its closing quote or, with
/// none, to the end of the bytes: the same for a whole line, a slice and a
/// row's start, so a level word after an unclosed quote never counts, and a
/// string cut by a window keeps its colour. It also keeps the pass linear:
/// an unclosed quote is matched once, to the end, where a string that had to
/// close was tried from every quote of `\" 1 \" 1 …` to the line's end.
macro_rules! string {
    () => {
        r#""(?:[^"\\]|\\.)*(?:"|\\?\z)|\B'(?:[^'\\]|\\.)*(?:'|\\?\z)"#
    };
}

/// Paths of two or more `/` segments.
macro_rules! path {
    () => {
        r"(?:~|\.\.?|\B)(?:/[A-Za-z0-9._@%+~\-]+){2,}/?"
    };
}

macro_rules! hex {
    () => {
        r"\b0[xX][[:xdigit:]]+\b"
    };
}

macro_rules! number {
    () => {
        r"\b\d+(?:\.\d+)?"
    };
}

/// Each pattern's index in the regex, earliest first: at the same start an
/// earlier one wins.
const TIMESTAMP: usize = 0;
const LEVEL: usize = 1;
const UUID: usize = 2;
const URL: usize = 3;
const IP: usize = 4;
const STRING: usize = 5;
const PATH: usize = 6;
const HEX: usize = 7;

/// The generic pass's patterns, one per kind, in the order above. Compiled
/// with Unicode off, so classes are ASCII and invalid UTF-8 is just bytes.
const PATTERNS: [&str; 9] = [
    timestamp!(),
    level!(),
    uuid!(),
    url!(),
    ip!(),
    string!(),
    path!(),
    hex!(),
    number!(),
];

/// The patterns as one alternation with a group per kind, for comparing
/// engines (the `line_cost` example).
pub const PATTERN: &str = concat!(
    "(",
    timestamp!(),
    ")|(",
    level!(),
    ")|(",
    uuid!(),
    ")|(",
    url!(),
    ")|(",
    ip!(),
    ")|(",
    string!(),
    ")|(",
    path!(),
    ")|(",
    hex!(),
    ")|(",
    number!(),
    ")",
);

/// A multi-pattern regex: a match carries the pattern that matched, so no
/// capture groups are resolved (with them a token-dense 64 KiB line took
/// over 3 ms; without, under 0.5 ms). Built by [`prepare`].
static GENERIC: OnceLock<Regex> = OnceLock::new();

fn build(patterns: &[&str]) -> Regex {
    Regex::builder()
        .syntax(syntax::Config::new().unicode(false).utf8(false))
        .configure(Regex::config().utf8_empty(false))
        .build_many(patterns)
        .expect("the generic patterns compile")
}

/// Compiles the generic pass's regex, once per process: a millisecond or
/// two, so off the UI thread.
pub(crate) fn prepare() -> &'static Regex {
    GENERIC.get_or_init(|| build(&PATTERNS))
}

pub(crate) fn is_prepared() -> bool {
    GENERIC.get().is_some()
}

/// Where the URL starting at `start`, whose scheme ends at `body`, ends, by
/// fe-terminal's rule (`crates/fe-terminal/src/links.rs`, `url_end`): at
/// whitespace, a control byte, `<` or `>`, at a closing bracket with no
/// opener inside the URL, or at a quote closing the one just before it, with
/// trailing `.,;:!?` dropped. One forward scan over the URL's bytes.
fn url_end(bytes: &[u8], start: usize, body: usize) -> usize {
    const OPEN: [u8; 3] = *b"([{";
    const CLOSE: [u8; 3] = *b")]}";
    const QUOTES: [u8; 3] = *b"\"'`";
    let quoted_by = start.checked_sub(1).map(|i| bytes[i]);
    let mut depth = [0usize; 3];
    let mut open_quote = [false; 3];
    let mut at = body;
    while let Some(&b) = bytes.get(at) {
        if b.is_ascii_whitespace() || b.is_ascii_control() || b == b'<' || b == b'>' {
            break;
        }
        if let Some(k) = OPEN.iter().position(|&o| o == b) {
            depth[k] += 1;
        } else if let Some(k) = CLOSE.iter().position(|&c| c == b) {
            if depth[k] == 0 {
                break;
            }
            depth[k] -= 1;
        } else if let Some(k) = QUOTES.iter().position(|&q| q == b) {
            if open_quote[k] {
                open_quote[k] = false;
            } else if quoted_by == Some(b) {
                break;
            } else {
                open_quote[k] = true;
            }
        }
        at += 1;
    }
    while at > body && matches!(bytes[at - 1], b'.' | b',' | b';' | b':' | b'!' | b'?') {
        at -= 1;
    }
    at
}

/// What a generic scan saw, beyond its spans.
pub(crate) struct Scan {
    /// The first level word and where it starts, in the line's bytes.
    pub(crate) first_level: Option<(usize, Level)>,
    /// A timestamp at the start, or just after a leading `[`.
    pub(crate) leading_timestamp: bool,
}

impl Scan {
    /// The level the scan gives the line: its first level word, if that
    /// starts within the first 64 bytes.
    pub(crate) fn level(&self) -> Option<Level> {
        self.first_level
            .filter(|(at, _)| *at < LEVEL_WINDOW)
            .map(|(_, level)| level)
    }
}

/// Styles `bytes`, which start at `base` in their line, appending spans in
/// the line's offsets.
pub(crate) fn style(bytes: &[u8], base: usize, out: &mut Vec<Span>) -> Scan {
    let mut scan = Scan {
        first_level: None,
        leading_timestamp: false,
    };
    style_range(prepare(), bytes, 0..bytes.len(), base, &mut scan, out);
    scan
}

/// Styles `range` of `bytes`, every match inside it. Look-arounds still see
/// the bytes either side.
fn style_range(
    regex: &Regex,
    bytes: &[u8],
    range: Range<usize>,
    base: usize,
    scan: &mut Scan,
    out: &mut Vec<Span>,
) {
    let mut at = range.start;
    while at < range.end {
        let input = Input::new(bytes)
            .range(at..range.end)
            .anchored(Anchored::No);
        let Some(m) = regex.search(&input) else {
            break;
        };
        let (start, mut end) = (m.start(), m.end());
        at = end.max(start + 1);
        let name = match m.pattern().as_usize() {
            TIMESTAMP => {
                if start == 0 || (start == 1 && bytes[0] == b'[') {
                    scan.leading_timestamp = base == 0;
                }
                names::TIMESTAMP
            }
            LEVEL => {
                let level = Level::parse(&bytes[start..end]).expect("a level word");
                scan.first_level.get_or_insert((base + start, level));
                level.name()
            }
            URL => {
                let body = end;
                end = url_end(bytes, start, body);
                if end <= body {
                    // A scheme with no URL after it: its text is styled once,
                    // where no scheme can match (that needs its `://`), and
                    // the scan goes on after it. Retrying from `start + 1`
                    // matched each shorter suffix of the scheme in turn.
                    style_range(regex, bytes, start..body - 3, base, scan, out);
                    at = body;
                    continue;
                }
                // What follows the URL is styled on its own.
                at = end;
                names::ADDRESS
            }
            UUID | HEX => names::ID,
            IP | PATH => names::ADDRESS,
            STRING => names::STRING,
            _ => names::NUMBER,
        };
        out.push(Span {
            range: (base + start) as u32..(base + end) as u32,
            name,
        });
    }
}

/// The head rule for a line no structured lexer claimed.
pub(crate) fn head(line: &[u8], leading_timestamp: bool) -> Head {
    match line.first() {
        None => Head::Continuation,
        Some(b) if b.is_ascii_whitespace() => Head::Continuation,
        _ if leading_timestamp => Head::Start,
        _ => Head::Unknown,
    }
}

/// Styles a whole line, or the start of one, with the generic pass.
pub(crate) fn style_line(line: &[u8], out: &mut Vec<Span>) -> LineFacts {
    let scan = style(line, 0, out);
    LineFacts {
        head: head(line, scan.leading_timestamp),
        level: scan.level(),
    }
}
