//! Detection over a byte-bounded sample (§3), for the generic and
//! structured layers. L2 adds the catalogue's scoring ahead of these.

use crate::structured::{LOGFMT_MIN_PAIRS, is_json_object, logfmt_pairs};
use crate::{CAP, Styler};

/// Detection reads at most this many bytes from the start of the text.
pub const SAMPLE_BYTES: usize = 1 << 20;

/// Detection scores at most this many non-blank lines.
pub const SAMPLE_LINES: usize = 1000;

/// Whether a sample line matches a layer.
type Matcher = fn(&[u8]) -> bool;

/// How a file came to log mode.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// By its name or extension (`.log`, a `logs` directory, …): it gets the
    /// generic layer when nothing else is detected.
    ByName,
    /// By its content: it enters only if a layer is detected and its first
    /// line matches that layer.
    ByContent,
}

/// Splits the sample into lines to score. `bytes` are the text's first bytes
/// (past [`SAMPLE_BYTES`] they are ignored), and `at_end` says whether they
/// reach the text's end. Lines are split at `\n` with a `\r` before it
/// dropped, blank lines are skipped, at most [`SAMPLE_LINES`] are kept, and
/// each is cut to [`CAP`] bytes. A last piece with no `\n` is kept only at
/// the text's end, so a newline-free file yields no lines.
pub fn sample_lines(bytes: &[u8], at_end: bool) -> Vec<&[u8]> {
    let at_end = at_end && bytes.len() <= SAMPLE_BYTES;
    let bytes = &bytes[..bytes.len().min(SAMPLE_BYTES)];
    let mut pieces: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    // `split` always yields a last piece: the text after the last `\n`.
    let last = pieces.pop();
    if at_end {
        pieces.extend(last);
    }
    pieces
        .into_iter()
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .take(SAMPLE_LINES)
        .map(|line| &line[..line.len().min(CAP)])
        .collect()
}

/// The layer for a sample from [`sample_lines`]: JSON lines if half the
/// lines are whole objects, else logfmt if half have three or more pairs,
/// else the generic layer for a file that entered by name. A file entering
/// by content also needs its first line to match the layer. `None` means not
/// a log. The styler returned is prepared ([`Styler::prepare`]).
pub fn detect(lines: &[&[u8]], entry: Entry) -> Option<Styler> {
    fn is_logfmt(line: &[u8]) -> bool {
        logfmt_pairs(line) >= LOGFMT_MIN_PAIRS
    }
    let layers: [(Styler, Matcher); 2] = [
        (Styler::JsonLines, is_json_object),
        (Styler::Logfmt, is_logfmt),
    ];
    let styler = lines
        .first()
        .and_then(|first| {
            layers.into_iter().find_map(|(styler, matches)| {
                let score = lines.iter().filter(|line| matches(line)).count();
                (score * 2 >= lines.len() && (entry == Entry::ByName || matches(first)))
                    .then_some(styler)
            })
        })
        .or((entry == Entry::ByName).then_some(Styler::Generic));
    // Detection runs off the UI thread: compile here, not in a frame.
    if let Some(styler) = &styler {
        styler.prepare();
    }
    styler
}
