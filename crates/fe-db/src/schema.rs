//! A connection's schema: its databases and their tables, views, columns,
//! indexes and triggers.

/// Every database a connection has open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schema {
    pub databases: Vec<SchemaDb>,
}

/// One database of a connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchemaDb {
    /// `main`, `temp` or an attached database's name.
    pub name: String,
    /// By name.
    pub tables: Vec<Table>,
    /// By name. A view has no indexes.
    pub views: Vec<Table>,
}

/// A table or a view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    /// In declaration order. Empty when they can't be read, as for a view
    /// that calls a function the hardened connection refuses, or a virtual
    /// table whose module isn't built in.
    pub columns: Vec<ColumnInfo>,
    /// By name. An index a `PRIMARY KEY` made is left out: the columns'
    /// [`ColumnInfo::primary_key`] say it.
    pub indexes: Vec<Index>,
    /// The names of the triggers on it, by name.
    pub triggers: Vec<String>,
}

/// A table's or view's column.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    /// As declared; empty when no type was.
    pub decl_type: String,
    pub not_null: bool,
    /// The default's SQL text, as declared.
    pub default: Option<String>,
    /// The column's 1-based place in the primary key, 0 when it isn't in it.
    pub primary_key: u32,
    /// A virtual table's hidden column, which `SELECT *` leaves out. A
    /// generated column isn't hidden.
    pub hidden: bool,
}

/// An index on a table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub unique: bool,
    /// Its key columns, in order; an expression is an empty string.
    pub columns: Vec<String>,
}
