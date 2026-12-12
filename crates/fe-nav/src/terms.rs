//! Search words: code and plain-language questions cut into the same
//! lowercase words, so a question meets the code it asks about.
//!
//! [`words`] splits identifiers at `_`, case changes and digits, so
//! `retryRequest`, `retry_request` and `RetryRequest` all give *retry* and
//! *request*, plus the whole identifier for an exact match. Each part goes
//! through [`fold`], a deliberately small English suffix folder, so
//! *retries*, *retried* and *retrying* all give *retry*. [`query_words`]
//! does the same to a question and drops its question and filler words.
//!
//! Code and questions go through the same [`words`]: an index and a query
//! never disagree about a word.

use std::borrow::Cow;

/// Question and filler words [`query_words`] drops.
const STOP_WORDS: &[&str] = &[
    "where", "what", "how", "which", "who", "why", "when", "do", "does", "did", "we", "i", "you",
    "the", "a", "an", "is", "are", "of", "in", "to", "for", "on", "it", "this", "that", "and",
    "or", "with", "find", "show", "me",
];

/// Pure numbers longer than this many digits are dropped.
const MAX_NUMBER_DIGITS: usize = 4;

/// Appends the search words of `text`, which may be code or prose, to
/// `out`, in order and with repeats, so a caller can count them.
///
/// `text` is cut at anything that isn't alphanumeric or `_`. Each
/// identifier is split at `_`, at a lower→upper case change
/// (`retryRequest`), before the last capital of a run followed by a
/// lowercase letter (`HTTPServer` → *http*, *server*), and between letters
/// and digits (`utf16` → *utf*, *16*). Each part is lowercased and
/// [folded](fold). An identifier of more than one part is also given whole,
/// lowercased and unfolded, first: `retry_request` gives *retry_request*,
/// *retry*, *request*. Single characters and pure numbers of more than 4
/// digits are dropped.
pub fn words(text: &str, out: &mut Vec<String>) {
    words_except(text, |_| false, out);
}

/// [`words`], minus question and filler words such as *where*, *do* and
/// *we*, each word once, in order: "where do we retry LSP requests?" gives
/// *retry*, *lsp*, *request*. The parts of an identifier are filtered too,
/// though the identifier itself is kept: `find_me` gives only *find_me*. A
/// question made only of such words keeps them, so "where" alone still
/// searches.
pub fn query_words(question: &str) -> Vec<String> {
    let mut found = Vec::new();
    words_except(question, |word| STOP_WORDS.contains(&word), &mut found);
    if found.is_empty() {
        words(question, &mut found);
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|word| seen.insert(word.clone()));
    found
}

/// [`words`], leaving out each part that `skip` matches in lowercase before
/// it's folded. An identifier of more than one part is still given whole.
fn words_except(text: &str, skip: impl Fn(&str) -> bool, out: &mut Vec<String>) {
    pieces(text, |piece| match piece {
        Piece::Whole(token) => push(out, token.to_lowercase()),
        Piece::Part(part) => {
            let lower = part.to_lowercase();
            if skip(&lower) {
                return;
            }
            let word = match fold(&lower) {
                Cow::Borrowed(_) => lower,
                Cow::Owned(folded) => folded,
            };
            push(out, word);
        }
    });
}

/// One piece of `text` that [`words`] turns into a search word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    /// An identifier of more than one part, whole, as written: its word is
    /// it lowercased.
    Whole(&'a str),
    /// A part of an identifier, as written: its word is it lowercased, then
    /// [folded](fold).
    Part(&'a str),
}

/// Calls `f` with each piece of `text` that [`words`] makes a word of, in
/// [`words`]' order, without collecting them. A piece's word may still be
/// dropped as a single character or a long number ([`kept`]).
pub(crate) fn pieces<'a>(text: &'a str, mut f: impl FnMut(Piece<'a>)) {
    for token in text
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|token| !token.is_empty())
    {
        // The whole identifier comes first, so its first part waits until
        // a second shows there's more than one.
        let mut first = None;
        let mut count = 0usize;
        split_identifier(token, |part| {
            match count {
                0 => first = Some(part),
                1 => {
                    f(Piece::Whole(token));
                    f(Piece::Part(first.take().expect("the first part")));
                    f(Piece::Part(part));
                }
                _ => f(Piece::Part(part)),
            }
            count += 1;
        });
        if let Some(part) = first {
            f(Piece::Part(part));
        }
    }
}

/// Pushes `word` unless it's a single character or a long number.
fn push(out: &mut Vec<String>, word: String) {
    if kept(&word) {
        out.push(word);
    }
}

/// Whether [`words`] keeps `word`, a lowercased and folded piece: it isn't
/// a single character or a pure number of more than 4 digits.
pub(crate) fn kept(word: &str) -> bool {
    let mut chars = word.chars();
    if chars.next().is_none() || chars.next().is_none() {
        return false;
    }
    !(word.len() > MAX_NUMBER_DIGITS && word.bytes().all(|b| b.is_ascii_digit()))
}

/// Calls `part` with each part of one identifier, as [`words`] splits it,
/// not lowercased.
fn split_identifier<'a>(token: &'a str, mut part: impl FnMut(&'a str)) {
    for piece in token.split('_').filter(|piece| !piece.is_empty()) {
        let mut chars = piece.char_indices().peekable();
        let Some((_, mut prev)) = chars.next() else {
            continue;
        };
        let mut start = 0;
        while let Some((at, cur)) = chars.next() {
            let next = chars.peek().map(|&(_, c)| c);
            let boundary = (prev.is_lowercase() && cur.is_uppercase())
                || (prev.is_uppercase()
                    && cur.is_uppercase()
                    && next.is_some_and(char::is_lowercase))
                || (prev.is_alphabetic() && cur.is_numeric())
                || (prev.is_numeric() && cur.is_alphabetic());
            if boundary {
                part(&piece[start..at]);
                start = at;
            }
            prev = cur;
        }
        part(&piece[start..]);
    }
}

/// Folds a lowercase English word's plural or verb ending, so the forms of
/// a word meet: *retries*, *retried* and *retrying* give *retry*,
/// *requests* gives *request*, *mapped* gives *map*.
///
/// It is deliberately small, not a stemmer: a few suffix rules, applied in
/// order, each only when enough of the word is left.
///
/// 1. Plurals: `-ies` → `-y`; `-es` after s, x, z, ch or sh dropped; a
///    final `-s` dropped except after s, u or i (*status*, *class* and
///    *apis* stay).
/// 2. Verb endings: `-ied` → `-y`; `-ing` and `-ed` dropped when at least 3
///    letters remain, undoubling a doubled final consonant other than l, s
///    or z (*running* → *run*, but *called* → *call*) when 3 letters still
///    remain then (*added* → *add*).
///
/// The words it gives aren't always English (*strings* gives *str*); they
/// only need to agree, as code and questions are folded alike. Forms it
/// doesn't fold, such as *parse* beside *parsing*, don't meet.
pub fn fold(word: &str) -> Cow<'_, str> {
    match fold_split(word) {
        (stem, "") if stem.len() == word.len() => Cow::Borrowed(word),
        (stem, tail) => Cow::Owned(format!("{stem}{tail}")),
    }
}

/// [`fold`] without allocating: the folded word is always a prefix of
/// `word` followed by nothing or *y*, given as that prefix and that tail.
pub(crate) fn fold_split(word: &str) -> (&str, &'static str) {
    let (stem, tail) = fold_plural(word).unwrap_or((word, ""));
    // A plural folded to *-y* has no verb ending left to fold.
    if !tail.is_empty() {
        return (stem, tail);
    }
    fold_verb(stem).unwrap_or((stem, ""))
}

fn letters(word: &str) -> usize {
    word.chars().count()
}

fn fold_plural(word: &str) -> Option<(&str, &'static str)> {
    if let Some(stem) = word.strip_suffix("ies").filter(|stem| letters(stem) >= 2) {
        return Some((stem, "y"));
    }
    if let Some(stem) = word.strip_suffix("es").filter(|stem| letters(stem) >= 3)
        && ["s", "x", "z", "ch", "sh"]
            .iter()
            .any(|end| stem.ends_with(end))
    {
        return Some((stem, ""));
    }
    let stem = word.strip_suffix('s').filter(|stem| letters(stem) >= 3)?;
    (!stem.ends_with(['s', 'u', 'i'])).then_some((stem, ""))
}

fn fold_verb(word: &str) -> Option<(&str, &'static str)> {
    if let Some(stem) = word.strip_suffix("ied").filter(|stem| letters(stem) >= 2) {
        return Some((stem, "y"));
    }
    let stem = (word.strip_suffix("ing"))
        .or_else(|| word.strip_suffix("ed"))
        .filter(|stem| letters(stem) >= 3)?;
    let mut chars = stem.chars().rev();
    let (last, before) = (chars.next(), chars.next());
    let doubled = last == before
        && last.is_some_and(|c| c.is_ascii_alphabetic() && !"aeioulsz".contains(c))
        && letters(stem) >= 4;
    Some(if doubled {
        (&stem[..stem.len() - 1], "")
    } else {
        (stem, "")
    })
}
