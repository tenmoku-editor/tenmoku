//! Results written out: CSV and JSON, and TSV for the clipboard.
//!
//! The CSV and JSON writers take rows a page at a time, so a whole result set never
//! sits in memory to be exported ([`Database::run_all`](crate::Database::run_all)).

use std::{
    collections::HashSet,
    io::{self, Write},
};

use crate::value::{Column, Row, Value};

/// A value as text: NULL empty, a real as the grid shows it (`1.0`), a blob
/// as lowercase hex.
fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Integer(n) => n.to_string(),
        Value::Real(x) => format!("{x:?}"),
        Value::Text(text) => text.clone(),
        Value::Blob(bytes) => hex(bytes),
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0xf)]));
    }
    out
}

/// One CSV record of `fields`, as RFC 4180: comma-separated, ended by CRLF,
/// a field quoted when it holds a quote, a comma, CR or LF, with its quotes
/// doubled.
fn record<S: AsRef<str>>(
    out: &mut impl Write,
    fields: impl IntoIterator<Item = S>,
) -> io::Result<()> {
    for (i, field) in fields.into_iter().enumerate() {
        if i > 0 {
            out.write_all(b",")?;
        }
        let field = field.as_ref();
        if field.contains(['"', ',', '\r', '\n']) {
            out.write_all(b"\"")?;
            out.write_all(field.replace('"', "\"\"").as_bytes())?;
            out.write_all(b"\"")?;
        } else {
            out.write_all(field.as_bytes())?;
        }
    }
    out.write_all(b"\r\n")
}

/// The CSV header record: the columns' names. Written once, before the rows.
pub fn write_csv_header(out: &mut impl Write, columns: &[Column]) -> io::Result<()> {
    record(out, columns.iter().map(|column| &column.name))
}

/// `rows` as CSV records, a field for each of `columns`; NULL is empty.
pub fn write_csv(out: &mut impl Write, columns: &[Column], rows: &[Row]) -> io::Result<()> {
    for row in rows {
        record(
            out,
            (0..columns.len()).map(|i| row.get(i).map(plain).unwrap_or_default()),
        )?;
    }
    Ok(())
}

/// The columns' names as an object's keys: a name already taken gets `_2`,
/// `_3` and so on.
fn keys(columns: &[Column]) -> Vec<String> {
    let mut taken = HashSet::new();
    (columns.iter())
        .map(|column| {
            let mut key = column.name.clone();
            let mut n = 1;
            while !taken.insert(key.clone()) {
                n += 1;
                key = format!("{}_{n}", column.name);
            }
            key
        })
        .collect()
}

/// A value as JSON: NULL, integers and reals keep their types (an infinity,
/// which JSON can't say, is `null`), and a blob is its hex as a string.
fn json(out: &mut impl Write, value: &Value) -> io::Result<()> {
    let written = match value {
        Value::Null => serde_json::to_writer(out, &()),
        Value::Integer(n) => serde_json::to_writer(out, n),
        Value::Real(x) => serde_json::to_writer(out, x),
        Value::Text(text) => serde_json::to_writer(out, text),
        Value::Blob(bytes) => serde_json::to_writer(out, &hex(bytes)),
    };
    written.map_err(io::Error::from)
}

/// An array of objects keyed by column name, written a page at a time:
/// [`JsonWriter::begin`], [`JsonWriter::rows`] for each page, then
/// [`JsonWriter::end`], all to one `out`.
pub struct JsonWriter {
    keys: Vec<String>,
    /// A row has been written, so the next follows a comma.
    any: bool,
}

impl JsonWriter {
    /// Opens the array, for rows of `columns`.
    pub fn begin(out: &mut impl Write, columns: &[Column]) -> io::Result<JsonWriter> {
        out.write_all(b"[")?;
        Ok(JsonWriter {
            keys: keys(columns),
            any: false,
        })
    }

    /// Writes `rows`, an object each, its keys in the columns' order.
    pub fn rows(&mut self, out: &mut impl Write, rows: &[Row]) -> io::Result<()> {
        for row in rows {
            if self.any {
                out.write_all(b",")?;
            }
            self.any = true;
            out.write_all(b"{")?;
            for (i, key) in self.keys.iter().enumerate() {
                if i > 0 {
                    out.write_all(b",")?;
                }
                serde_json::to_writer(&mut *out, key)?;
                out.write_all(b":")?;
                json(out, row.get(i).unwrap_or(&Value::Null))?;
            }
            out.write_all(b"}")?;
        }
        Ok(())
    }

    /// Closes the array.
    pub fn end(self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(b"]")
    }
}

/// `rows` as one whole JSON array, as [`JsonWriter`] writes it.
pub fn write_json(out: &mut impl Write, columns: &[Column], rows: &[Row]) -> io::Result<()> {
    let mut writer = JsonWriter::begin(out, columns)?;
    writer.rows(out, rows)?;
    writer.end(out)
}

/// `row` as a tab-separated line, with no line end, for the clipboard: a tab
/// or line break within a value becomes a space.
pub fn tsv_line(row: &Row) -> String {
    let fields: Vec<String> = (row.iter())
        .map(|value| plain(value).replace(['\t', '\r', '\n'], " "))
        .collect();
    fields.join("\t")
}
