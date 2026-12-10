//! CSS abbreviations: `m10-20`, `bgc#fff`, `d:f`, `m10!`, joined by `+`,
//! expanded to `property: value;` rows, one per abbreviation.
//!
//! A piece is a property part and a value part. The property part is a
//! `css.json` key (`m`, `bgc`) or a property its characters abbreviate in
//! order (`bgi` is `background-image`); the value part is numbers with
//! units, `#` colours and keywords, joined by `-`. `:` ends the property
//! part where it would otherwise be a guess (`pos:a`); without one the
//! longest property part whose value part reads wins (`df` is `d`'s
//! keyword `f`).

use crate::data::{self, CssEntry as Entry};
use crate::{Error, Expansion, MAX_ELEMENTS, MAX_OUTPUT};

/// Properties whose bare numbers take no unit.
const UNITLESS: &[&str] = &[
    "line-height",
    "opacity",
    "z-index",
    "flex",
    "flex-grow",
    "flex-shrink",
    "order",
    "font-weight",
];

/// The longest abbreviation matched against property names by chance.
const MAX_FUZZY: usize = 32;

fn invalid(at: usize, message: &'static str) -> Error {
    Error::Invalid { at, message }
}

pub(crate) fn expand(abbreviation: &str) -> Result<Expansion, Error> {
    if abbreviation.len() > MAX_OUTPUT {
        return Err(Error::TooLarge);
    }
    let mut out = String::new();
    let mut stops = 0;
    let mut has_final = false;
    let mut at = 0;
    for (i, piece) in abbreviation.split('+').enumerate() {
        if i >= MAX_ELEMENTS {
            return Err(Error::TooLarge);
        }
        let text = declaration(piece).map_err(|e| match e {
            Error::Invalid { at: inner, message } => invalid(at + inner, message),
            other => other,
        })?;
        let (text, last) = renumber(&text, stops, has_final);
        has_final |= has_stop_zero(&text);
        stops = last;
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&text);
        if out.len() > MAX_OUTPUT {
            return Err(Error::TooLarge);
        }
        at += piece.len() + 1;
    }
    if !has_final {
        out.push_str("$0");
    }
    Ok(Expansion { snippet: out })
}

/// Whether `abbreviation` expands, for `is_known`.
pub(crate) fn is_known(word: &str) -> bool {
    !word.contains('+') && declaration(word).is_ok()
}

/// One abbreviation as snippet text, its stops numbered from 1.
fn declaration(piece: &str) -> Result<String, Error> {
    let (body, important) = match piece.strip_suffix('!') {
        Some(body) => (body, true),
        None => (piece, false),
    };
    if body.is_empty() || !body.is_ascii() {
        return Err(invalid(0, "expected a CSS property"));
    }
    let (entry, value) = split(body)?;
    if entry.property.is_empty() {
        // An at-rule snippet: its whole text, no value.
        return match (value, entry.default.as_deref()) {
            ("", Some(text)) => Ok(text.to_string()),
            _ => Err(invalid(0, "an at-rule takes no value")),
        };
    }
    let value_text = match values(entry, value, false)? {
        Some(text) => text,
        None => entry.default.clone().unwrap_or_else(|| "$1".to_string()),
    };
    let tail = if important { " !important" } else { "" };
    Ok(format!("{}: {value_text}{tail};", entry.property))
}

/// The entry and value part of `body`.
fn split(body: &str) -> Result<(&'static Entry, &str), Error> {
    if let Some(entry) = data::css_entry(body) {
        return Ok((entry, ""));
    }
    if let Some((before, after)) = body.split_once(':') {
        let Some(entry) = property(before) else {
            return Err(invalid(0, "unknown CSS property"));
        };
        values(entry, after, false)?;
        return Ok((entry, after));
    }
    let mut failure = None;
    let bytes = body.as_bytes();
    // A key and a value: the longest key first.
    for end in (1..body.len()).rev() {
        let Some(entry) = data::css_entry(&body[..end]) else {
            continue;
        };
        let rest = &body[end..];
        match values(entry, rest, bytes[end].is_ascii_alphabetic()) {
            Ok(_) => return Ok((entry, rest)),
            Err(e) => failure = failure.or(Some(e)),
        }
    }
    if let Some(entry) = fuzzy(body) {
        return Ok((entry, ""));
    }
    for end in (1..body.len()).rev() {
        if bytes[end].is_ascii_alphabetic() {
            continue;
        }
        let Some(entry) = fuzzy(&body[..end]) else {
            continue;
        };
        match values(entry, &body[end..], false) {
            Ok(_) => return Ok((entry, &body[end..])),
            Err(e) => failure = failure.or(Some(e)),
        }
    }
    Err(failure.unwrap_or_else(|| invalid(0, "unknown CSS property")))
}

/// A key, else a property the word abbreviates.
fn property(word: &str) -> Option<&'static Entry> {
    data::css_entry(word).or_else(|| fuzzy(word))
}

/// The property `word`'s characters abbreviate.
fn fuzzy(word: &str) -> Option<&'static Entry> {
    if word.is_empty() || word.len() > MAX_FUZZY || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let word = word.to_ascii_lowercase();
    let mut best: Option<(usize, &Entry)> = None;
    for candidate in data::css_properties() {
        let Some(score) = score(word.as_bytes(), candidate.property.as_bytes()) else {
            continue;
        };
        let better = match best {
            None => true,
            Some((s, b)) => {
                score > s || (score == s && candidate.property.len() < b.property.len())
            }
        };
        if better {
            best = Some((score, candidate));
        }
    }
    best.map(|(_, entry)| entry)
}

/// How well `word` abbreviates `property`: its characters in order, the
/// first on the property's first, counting those that start one of the
/// property's `-` words. `None` if it doesn't.
fn score(word: &[u8], property: &[u8]) -> Option<usize> {
    if property.first() != word.first() {
        return None;
    }
    let starts = |j: usize| j == 0 || property[j - 1] == b'-';
    // best[i][j]: the best score matching word[i..] in property[j..].
    let (n, m) = (word.len(), property.len());
    let mut best = vec![vec![None::<usize>; m + 1]; n + 1];
    best[n].fill(Some(0));
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let skip = best[i][j + 1];
            let take = if word[i] == property[j] {
                best[i + 1][j + 1].map(|s| s + usize::from(starts(j)))
            } else {
                None
            };
            best[i][j] = skip.max(take);
        }
    }
    // The first character takes the property's first.
    best[1][1].map(|s| s + 1)
}

/// The text of `value`, `None` if it's empty; `keyword_only` when it is a
/// word that would otherwise be a guess, so it must be one of the keywords.
fn values(entry: &Entry, value: &str, keyword_only: bool) -> Result<Option<String>, Error> {
    if value.is_empty() {
        return Ok(None);
    }
    let unitless = UNITLESS.contains(&entry.property.as_str());
    let bytes = value.as_bytes();
    let mut parts = Vec::new();
    let mut i = 0;
    loop {
        let start = i;
        let b = *bytes.get(i).ok_or(invalid(i, "expected a value"))?;
        if b == b'#' {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
                i += 1;
            }
            parts.push(colour(&value[start + 1..i]).ok_or(invalid(start, "expected a colour"))?);
        } else if b.is_ascii_digit()
            || b == b'.'
            || (b == b'-'
                && bytes
                    .get(i + 1)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'.'))
        {
            i += 1;
            while bytes
                .get(i)
                .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
            {
                i += 1;
            }
            let number = &value[start..i];
            if number.trim_start_matches('-').matches('.').count() > 1
                || !number.bytes().any(|c| c.is_ascii_digit())
            {
                return Err(invalid(start, "expected a number"));
            }
            let unit_start = i;
            while bytes
                .get(i)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'%')
            {
                i += 1;
            }
            parts.push(with_unit(number, &value[unit_start..i], unitless));
        } else if b.is_ascii_alphabetic() {
            if keyword_only && start > 0 {
                return Err(invalid(start, "expected a number"));
            }
            i += 1;
            while let Some(&c) = bytes.get(i) {
                let more = c.is_ascii_alphabetic()
                    || (c == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_alphabetic));
                if !more {
                    break;
                }
                i += 1;
            }
            let word = &value[start..i];
            match keyword(&entry.keywords, word) {
                Some(k) => parts.push(k),
                None if keyword_only => return Err(invalid(start, "unknown keyword")),
                None => parts.push(word.to_string()),
            }
        } else {
            return Err(invalid(start, "expected a value"));
        }
        match bytes.get(i) {
            None => break,
            Some(b'-') => {
                i += 1;
                if i == bytes.len() {
                    return Err(invalid(i, "expected a value after `-`"));
                }
            }
            Some(_) => return Err(invalid(i, "expected `-` between values")),
        }
    }
    Ok(Some(parts.join(" ")))
}

fn with_unit(number: &str, unit: &str, unitless: bool) -> String {
    let unit = match unit {
        "p" => "%",
        "e" => "em",
        "r" => "rem",
        "x" => "ex",
        other => other,
    };
    let zero = number
        .trim_start_matches('-')
        .bytes()
        .all(|c| c == b'0' || c == b'.');
    if !unit.is_empty() {
        format!("{number}{unit}")
    } else if unitless || zero {
        number.to_string()
    } else {
        format!("{number}px")
    }
}

/// `#f` as `#fff`, `#f0` as `#f0f0f0`, other lengths as written.
fn colour(hex: &str) -> Option<String> {
    match hex.len() {
        0 => None,
        1 => Some(format!("#{}", hex.repeat(3))),
        2 => Some(format!("#{}", hex.repeat(3))),
        _ => Some(format!("#{hex}")),
    }
}

/// The keyword `word` abbreviates: itself, a keyword it starts, else the
/// shortest whose characters it has in order from the first.
fn keyword(keywords: &[String], word: &str) -> Option<String> {
    let word = word.to_ascii_lowercase();
    if let Some(k) = keywords.iter().find(|k| **k == word) {
        return Some(k.clone());
    }
    if let Some(k) = keywords.iter().find(|k| k.starts_with(&word)) {
        return Some(k.clone());
    }
    keywords
        .iter()
        .filter(|k| score(word.as_bytes(), k.as_bytes()).is_some())
        .min_by_key(|k| k.len())
        .cloned()
}

/// `text` with its stops numbered after `offset`; `$0` stays unless one has
/// been given (`has_final`), and then is a stop of its own. Returns the
/// text and the last number used.
fn renumber(text: &str, offset: u32, has_final: bool) -> (String, u32) {
    let max = stops_in(text).max().unwrap_or(0);
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\\' => {
                out.push(ch);
                if let Some((_, next)) = chars.next() {
                    out.push(next);
                }
            }
            '$' => {
                let rest = &text[i + 1..];
                let (braced, digits) = match rest.strip_prefix('{') {
                    Some(r) => (true, r),
                    None => (false, rest),
                };
                let len = digits.bytes().take_while(u8::is_ascii_digit).count();
                if len == 0 || len > 9 {
                    out.push(ch);
                    continue;
                }
                let n: u32 = digits[..len].parse().unwrap_or(0);
                let number = match n {
                    0 if has_final => offset + max + 1,
                    0 => 0,
                    n => offset + n,
                };
                out.push('$');
                if braced {
                    out.push('{');
                }
                out.push_str(&number.to_string());
                for _ in 0..len + usize::from(braced) {
                    chars.next();
                }
            }
            _ => out.push(ch),
        }
    }
    let last = stops_in(&out).max().unwrap_or(0).max(offset);
    (out, last)
}

/// The stop numbers in `text`.
fn stops_in(text: &str) -> impl Iterator<Item = u32> + '_ {
    let mut found = Vec::new();
    let mut chars = text.char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            '$' => {
                let rest = &text[i + 1..];
                let digits = rest.strip_prefix('{').unwrap_or(rest);
                let len = digits.bytes().take_while(u8::is_ascii_digit).count();
                if let Ok(n) = digits[..len.min(9)].parse::<u32>() {
                    found.push(n);
                }
            }
            _ => {}
        }
    }
    found.into_iter()
}

fn has_stop_zero(text: &str) -> bool {
    text.contains("$0") || text.contains("${0")
}
