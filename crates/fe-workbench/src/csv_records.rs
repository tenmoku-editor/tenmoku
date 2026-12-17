//! An RFC 4180 reader for csv and tsv text that keeps where each field is,
//! so a table can be drawn over the buffer's own bytes.
//!
//! It never rejects input: rows may have different numbers of fields, text
//! after a closing quote stays in its field, a quote inside an unquoted
//! field is ordinary text, and an unterminated quote runs to the end of the
//! text. Lines end with LF or CRLF; a CR on its own is data.

use std::borrow::Cow;
use std::ops::Range;

use unicode_width::UnicodeWidthStr;

/// One record: its fields, and the rows of the text it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Each field's byte range in the text, with the quotes of a quoted
    /// field and without the separator or line ending after it.
    pub fields: Vec<Range<usize>>,
    /// The zero-based rows, more than one when a quoted field holds a line
    /// break.
    pub rows: Range<u32>,
}

/// The records of `text`, split on `separator`: `b','` for csv, `b'\t'` for
/// tsv. It must be ASCII, and not a quote or a line break.
///
/// An empty text has no records, and a final line ending does not start one.
/// An empty line is a record of one empty field.
pub fn records(text: &str, separator: u8) -> Vec<Record> {
    debug_assert!(separator.is_ascii() && !b"\"\r\n".contains(&separator));
    let bytes = text.as_bytes();
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let (mut at, mut row, mut first_row) = (0, 0, 0);
    // A separator at the very end still has an empty field after it.
    while at < bytes.len() || !fields.is_empty() {
        let start = at;
        if bytes.get(at) == Some(&b'"') {
            at += 1;
            while at < bytes.len() {
                match bytes[at] {
                    b'"' if bytes.get(at + 1) == Some(&b'"') => at += 2,
                    b'"' => {
                        at += 1;
                        break;
                    }
                    byte => {
                        row += u32::from(byte == b'\n');
                        at += 1;
                    }
                }
            }
        }
        while at < bytes.len() && bytes[at] != separator && bytes[at] != b'\n' {
            at += 1;
        }
        let end_byte = bytes.get(at).copied();
        // The CR of a CRLF is part of the line ending, not of the field.
        let crlf = end_byte == Some(b'\n') && at > start && bytes[at - 1] == b'\r';
        fields.push(start..at - usize::from(crlf));
        if end_byte.is_some() {
            at += 1;
        }
        if end_byte != Some(separator) {
            records.push(Record {
                fields: std::mem::take(&mut fields),
                rows: first_row..row + 1,
            });
            row += 1;
            first_row = row;
        }
    }
    records
}

/// The value of a field, given its text as [`records`] delimits it: a quoted
/// field loses its quotes and has each `""` read as `"`.
pub fn unquote(field: &str) -> Cow<'_, str> {
    let Some(mut rest) = field.strip_prefix('"') else {
        return Cow::Borrowed(field);
    };
    let mut value = String::with_capacity(rest.len());
    while let Some(quote) = rest.find('"') {
        value.push_str(&rest[..quote]);
        rest = &rest[quote + 1..];
        let Some(after) = rest.strip_prefix('"') else {
            // The closing quote; anything after it is kept as it is.
            break;
        };
        value.push('"');
        rest = after;
    }
    value.push_str(rest);
    Cow::Owned(value)
}

/// The text of a field holding `value`, split on `separator`, which
/// [`records`] then [`unquote`] read back as `value`: quoted, each quote
/// doubled, if it holds the separator, a quote, a CR or an LF, or if
/// `quoted` (the field it replaces was quoted); else `value` as it is. A tsv
/// field is quoted the same way, as [`records`] reads quotes there too.
pub fn quote(value: &str, separator: u8, quoted: bool) -> Cow<'_, str> {
    let special = |byte: u8| byte == separator || matches!(byte, b'"' | b'\r' | b'\n');
    if !quoted && !value.bytes().any(special) {
        return Cow::Borrowed(value);
    }
    let mut field = String::with_capacity(value.len() + 2);
    field.push('"');
    field.push_str(&value.replace('"', "\"\""));
    field.push('"');
    Cow::Owned(field)
}

/// The columns `field` takes on screen, wide characters counting 2. A field
/// over several lines is as wide as its widest line.
pub fn display_width(field: &str) -> usize {
    field.lines().map(UnicodeWidthStr::width).max().unwrap_or(0)
}
