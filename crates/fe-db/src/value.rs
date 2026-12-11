//! What a result set holds: its columns and rows of values.

/// One value in a row, as the engine stored it.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Integer(i64),
    Real(f64),
    /// Text, with any bytes that aren't UTF-8 replaced by U+FFFD.
    Text(String),
    Blob(Vec<u8>),
}

/// A result set's column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The type the column was declared with, when it comes straight from a
    /// table's column (not an expression).
    pub decl_type: Option<String>,
}

/// One row of a result set, a value per column.
pub type Row = Vec<Value>;
