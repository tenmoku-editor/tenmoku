//! Line-local log styling (docs/decisions/ywp7wcc7qq-log-viewer.md §2).
//!
//! A line goes in, styled byte ranges come out, with no memory of the lines
//! before it, so a frame styles only the rows it shows. Lines are bytes, so
//! the same code serves a lossy `FileText` row and a slice of a rope.
//!
//! Three layers: the generic pass ([`Styler::Generic`]: timestamps, levels,
//! ids, addresses, strings and numbers), structured lines
//! ([`Styler::JsonLines`], [`Styler::Logfmt`]) and, from L2, lnav's format
//! catalogue. A line over [`CAP`] bytes gets the generic pass only, and a row
//! drawn in slices is styled over its visible slice ([`Styler::style_slice`]).
//! [`StyleCache`] keeps styled rows, and [`Budget`] caps the styling a frame
//! does at [`FRAME_BUDGET`], carrying the rest to the next frame.

use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

mod detect;
mod generic;
mod structured;

pub use detect::{Entry, SAMPLE_BYTES, SAMPLE_LINES, detect, sample_lines};
#[doc(hidden)]
pub use generic::PATTERN as GENERIC_PATTERN;

/// The highlight names the styler emits. fe-syntax aliases each onto a name
/// every built-in theme colours, so `Highlight::from_capture` resolves them.
pub mod names {
    pub const TIMESTAMP: &str = "log.timestamp";
    pub const LEVEL_FATAL: &str = "log.level.fatal";
    pub const LEVEL_ERROR: &str = "log.level.error";
    pub const LEVEL_WARNING: &str = "log.level.warning";
    pub const LEVEL_INFO: &str = "log.level.info";
    pub const LEVEL_DEBUG: &str = "log.level.debug";
    pub const LEVEL_TRACE: &str = "log.level.trace";
    /// JSON and logfmt keys.
    pub const KEY: &str = "log.key";
    pub const STRING: &str = "log.string";
    pub const NUMBER: &str = "log.number";
    /// JSON's `true`, `false` and `null`.
    pub const LITERAL: &str = "log.literal";
    /// UUIDs, hex, trace and span ids.
    pub const ID: &str = "log.id";
    /// URLs, IPv4 and IPv6 addresses, paths.
    pub const ADDRESS: &str = "log.address";
    /// Loggers and callers.
    pub const SOURCE: &str = "log.source";

    /// Every name above.
    pub const ALL: &[&str] = &[
        TIMESTAMP,
        LEVEL_FATAL,
        LEVEL_ERROR,
        LEVEL_WARNING,
        LEVEL_INFO,
        LEVEL_DEBUG,
        LEVEL_TRACE,
        KEY,
        STRING,
        NUMBER,
        LITERAL,
        ID,
        ADDRESS,
        SOURCE,
    ];
}

/// A line longer than this gets the generic pass only, with no structured
/// lexing (and, from L2, no catalogue regex). It is also fe-display's
/// `MAX_SHAPED_ROW_BYTES`, past which a row is laid out in slices.
pub const CAP: usize = 8 * 1024;

/// A slice of a row over [`CAP`] is styled with this many bytes either side.
pub const SLICE_MARGIN: usize = 256;

/// The styling one frame may do.
pub const FRAME_BUDGET: Duration = Duration::from_millis(2);

/// A styled range of one line, in the line's bytes, with a highlight name
/// from [`names`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<u32>,
    pub name: &'static str,
}

/// Whether a line starts a log entry (§4).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// Starts with a timestamp, is a JSON object or has three logfmt pairs.
    Start,
    /// Blank, or starts with whitespace.
    Continuation,
    /// Anything else, treated as a head.
    Unknown,
}

/// A line's severity, lowest first.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Trace,
    Debug,
    /// Info and notice.
    Info,
    Warning,
    /// Error, err and severe.
    Error,
    /// Fatal, critical, crit and panic.
    Fatal,
}

impl Level {
    /// Reads a level word, in any case: `warn`, `ERROR`, `Critical`.
    pub fn parse(word: &[u8]) -> Option<Level> {
        const WORDS: &[(&str, Level)] = &[
            ("trace", Level::Trace),
            ("debug", Level::Debug),
            ("info", Level::Info),
            ("notice", Level::Info),
            ("warn", Level::Warning),
            ("warning", Level::Warning),
            ("error", Level::Error),
            ("err", Level::Error),
            ("severe", Level::Error),
            ("fatal", Level::Fatal),
            ("crit", Level::Fatal),
            ("critical", Level::Fatal),
            ("panic", Level::Fatal),
        ];
        WORDS
            .iter()
            .find(|(w, _)| w.as_bytes().eq_ignore_ascii_case(word))
            .map(|(_, level)| *level)
    }

    /// The highlight name a word or value at this level is drawn in.
    pub fn name(self) -> &'static str {
        match self {
            Level::Trace => names::LEVEL_TRACE,
            Level::Debug => names::LEVEL_DEBUG,
            Level::Info => names::LEVEL_INFO,
            Level::Warning => names::LEVEL_WARNING,
            Level::Error => names::LEVEL_ERROR,
            Level::Fatal => names::LEVEL_FATAL,
        }
    }
}

/// What a line says about its entry (§4).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LineFacts {
    pub head: Head,
    /// From the line itself: a level key's value, or the line's first level
    /// word if it starts within its first 64 bytes.
    pub level: Option<Level>,
}

pub trait LineStyler: Send + Sync {
    /// Styles `line`, which has no line break, appending sorted,
    /// non-overlapping spans that start and end on char starts to `out`.
    fn style(&self, line: &[u8], out: &mut Vec<Span>) -> LineFacts;
}

/// A file's styling layer. Built off the UI thread, shared, and called in
/// place by the viewer's element and the editor's provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Styler {
    /// Timestamps, level words, ids, addresses, strings and numbers.
    Generic,
    /// Lines that are JSON objects: keys, values, and the common keys'
    /// roles. Other lines get the generic pass.
    JsonLines,
    /// `key=value` pairs with the same roles, the text around them generic.
    Logfmt,
}

impl LineStyler for Styler {
    fn style(&self, line: &[u8], out: &mut Vec<Span>) -> LineFacts {
        let from = out.len();
        let facts = if line.len() > CAP {
            generic::style_line(line, out)
        } else {
            match self {
                Styler::Generic => generic::style_line(line, out),
                Styler::JsonLines => structured::style_json(line, out),
                Styler::Logfmt => structured::style_logfmt(line, out),
            }
        };
        snap_to_char_starts(line, out, from);
        facts
    }
}

impl Styler {
    /// Compiles what this styler needs, once per process: call it off the UI
    /// thread before handing the styler to the UI, so no frame pays for it.
    /// [`detect`] does. Every layer falls back to the generic pass, so every
    /// layer prepares it.
    pub fn prepare(&self) {
        generic::prepare();
    }

    /// Whether [`Styler::prepare`] has run in this process.
    pub fn is_prepared(&self) -> bool {
        generic::is_prepared()
    }

    /// Styles the visible part of a row over [`CAP`] bytes: `window` is the
    /// row's bytes over [`slice_window`] of the visible slice. The generic
    /// pass runs over the window alone, so a span cut at its edge is drawn as
    /// far as it reaches: a string whose closing quote is past the window's
    /// end is a string to that end. A window that starts inside a string sees
    /// its quotes the wrong way round; nothing in it says otherwise. Spans are
    /// relative to the window's start.
    ///
    /// Every layer styles a long row this way; a row at or under the cap is
    /// styled whole with [`LineStyler::style`].
    pub fn style_slice(&self, window: &[u8], out: &mut Vec<Span>) {
        // The window may open mid-character: start at the next char start.
        let skip = window
            .iter()
            .take(3)
            .take_while(|b| is_continuation(**b))
            .count();
        let from = out.len();
        generic::style(&window[skip..], skip, out);
        snap_to_char_starts(window, out, from);
    }

    /// The facts of a row over [`CAP`] bytes, which [`Styler::style_slice`]
    /// doesn't give: `prefix` is the row's first [`SLICE_MARGIN`] bytes (or
    /// more). They agree with styling the whole row: a string open at the
    /// prefix's end runs to the row's end or its closing quote, either way
    /// past the prefix, so a level word inside it doesn't count.
    pub fn long_row_facts(&self, prefix: &[u8]) -> LineFacts {
        let prefix = &prefix[..prefix.len().min(SLICE_MARGIN)];
        generic::style_line(prefix, &mut Vec::new())
    }
}

/// The bytes of a row of `row_len` bytes to read for styling `slice` of it:
/// the slice and [`SLICE_MARGIN`] bytes either side, within the row.
pub fn slice_window(row_len: u64, slice: Range<u64>) -> Range<u64> {
    let margin = SLICE_MARGIN as u64;
    let end = slice.end.saturating_add(margin).min(row_len);
    slice.start.saturating_sub(margin).min(end)..end
}

fn is_continuation(b: u8) -> bool {
    b & 0xC0 == 0x80
}

/// The char start at or before byte `ix` of `line`. A char is one decoded
/// UTF-8 character, or one maximal invalid sequence as lossy decoding
/// replaces it (`<[u8]>::utf8_chunks`).
pub fn floor_char_start(line: &[u8], ix: usize) -> usize {
    if ix >= line.len() || !is_continuation(line[ix]) {
        return ix.min(line.len());
    }
    // A continuation byte belongs to the sequence of a lead byte at most
    // three bytes back, if that lead's sequence reaches it.
    for back in 1..=3 {
        let Some(lead) = ix.checked_sub(back) else {
            break;
        };
        if is_continuation(line[lead]) {
            continue;
        }
        let unit = line[lead..(lead + 4).min(line.len())]
            .utf8_chunks()
            .next()
            .map_or(1, |chunk| match chunk.valid().chars().next() {
                Some(c) => c.len_utf8(),
                None => chunk.invalid().len(),
            });
        return if back < unit { lead } else { ix };
    }
    ix
}

/// Moves the edges of `out[from..]` to char starts, dropping spans that
/// become empty. Flooring is monotone, so the spans stay sorted and apart.
fn snap_to_char_starts(line: &[u8], out: &mut Vec<Span>, from: usize) {
    let mut kept = from;
    for ix in from..out.len() {
        let range = &out[ix].range;
        let start = floor_char_start(line, range.start as usize) as u32;
        let end = floor_char_start(line, range.end as usize) as u32;
        if start < end {
            out[kept] = Span {
                range: start..end,
                name: out[ix].name,
            };
            kept += 1;
        }
    }
    out.truncate(kept);
}

/// The styling time one frame may spend: work runs through [`Budget::run`]
/// until [`FRAME_BUDGET`] (or the limit given) is spent, and is refused after
/// that. A frame that was refused work draws those rows plain and asks for
/// another frame ([`Budget::deferred`]).
#[derive(Debug)]
pub struct Budget {
    limit: Duration,
    spent: Duration,
    deferred: bool,
}

impl Budget {
    /// A frame's budget, [`FRAME_BUDGET`].
    pub fn frame() -> Self {
        Self::new(FRAME_BUDGET)
    }

    pub fn new(limit: Duration) -> Self {
        Budget {
            limit,
            spent: Duration::ZERO,
            deferred: false,
        }
    }

    /// The time spent in [`Budget::run`] so far.
    pub fn spent(&self) -> Duration {
        self.spent
    }

    pub fn is_spent(&self) -> bool {
        self.spent >= self.limit
    }

    /// Whether work was refused, so the frame should ask for another.
    pub fn deferred(&self) -> bool {
        self.deferred
    }

    /// Runs `f` and counts its time, unless the budget is spent: then it
    /// records the deferral and returns `None`. Work already started runs to
    /// its end, so a frame overshoots by at most one piece of work.
    pub fn run<T>(&mut self, f: impl FnOnce() -> T) -> Option<T> {
        if self.is_spent() {
            self.deferred = true;
            return None;
        }
        let start = Instant::now();
        let value = f();
        self.spent += start.elapsed();
        Some(value)
    }
}

/// Which styled row a [`StyleCache`] entry is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RowKey {
    /// The text's snapshot: the viewer's generation or the buffer's version.
    pub snapshot: u64,
    pub row: u64,
    /// The bytes of the row styled: the whole row, or a long row's slice.
    pub slice: Range<u64>,
}

/// A row's spans and facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledRow {
    pub spans: Vec<Span>,
    pub facts: LineFacts,
}

/// Styled rows of one text, keyed by [`RowKey`]. A new snapshot drops the
/// rows of the old one.
#[derive(Debug, Default)]
pub struct StyleCache {
    snapshot: Option<u64>,
    rows: HashMap<RowKey, StyledRow>,
}

impl StyleCache {
    /// Rows kept at most; past it the cache starts over. Far more than a
    /// screen.
    pub const MAX_ROWS: usize = 4096;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &RowKey) -> Option<&StyledRow> {
        self.rows.get(key)
    }

    /// The row at `key`, styled by `style` within `budget` if it isn't
    /// cached. `None` when the budget is spent: draw the row plain and ask
    /// for another frame, which styles it.
    pub fn style(
        &mut self,
        key: RowKey,
        budget: &mut Budget,
        style: impl FnOnce(&mut Vec<Span>) -> LineFacts,
    ) -> Option<&StyledRow> {
        if self.snapshot != Some(key.snapshot) {
            self.rows.clear();
            self.snapshot = Some(key.snapshot);
        }
        if self.rows.contains_key(&key) {
            return self.rows.get(&key);
        }
        let row = budget.run(|| {
            let mut spans = Vec::new();
            let facts = style(&mut spans);
            StyledRow { spans, facts }
        })?;
        if self.rows.len() >= Self::MAX_ROWS {
            self.rows.clear();
        }
        Some(self.rows.entry(key).or_insert(row))
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn clear(&mut self) {
        self.rows.clear();
    }
}
