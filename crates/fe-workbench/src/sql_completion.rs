//! Schema-aware completion in SQL editors, through each editor's completion
//! provider (`lsp.rs`), after whatever a language server offers.
//!
//! In a SQL editor ([`crate::sql_run`]'s gate) whose file has a connection,
//! the statement at the caret says what to offer ([`fe_db::completion_context`]):
//!
//! - **Tables and views** after `FROM`, `JOIN`, `INTO`, `UPDATE`, `TABLE` or
//!   a `FROM` list's `,`: each with its column count, and its columns as
//!   documentation. A name needing quotes is inserted quoted, and one not in
//!   `main` as `schema.name`, as is every one once a schema is typed.
//! - **A relation's columns** after `x.`, where `x` is an alias or table
//!   the statement names, or any table.
//! - **The statement's columns** where an expression goes: those of each
//!   table it names, a name two of them share qualified (`u.id`), then the
//!   tables themselves, by alias where they have one.
//!
//! It reads the schema the store keeps ([`crate::databases_store`]), never
//! the database: with none read yet, it asks the store to read it and
//! offers nothing this time, so typing on asks again. The store reads it
//! again after a run changes the schema, and on Refresh in the panel.
//!
//! As with [`crate::ignore_assist`], a buffer is helped only if all of its
//! open editors are SQL editors.

use std::{cell::RefCell, collections::HashSet, ops::Range};

use fe_buffer::{BufferId, Version};
use fe_db::{ColumnInfo, CompletionContext, Dialect, RelationRef, Schema, Table};
use fe_editor::completion::{CompletionItem, CompletionList};
use fe_gpui::EditorView;
use gpui::{App, Entity, WeakEntity};
use kiln_l10n::{tr, verbatim};
use lsp_types::CompletionItemKind;

use crate::{Workbench, databases_store};

#[cfg(test)]
#[path = "sql_completion_tests.rs"]
mod sql_completion_tests;

/// The character that asks for a relation's columns as it's typed.
pub(crate) const TRIGGER: &str = ".";

/// Below a language server's items, as snippets are.
const GROUP: u8 = 1;

/// The schema SQLite names first among those a bare name may be in.
const MAIN: &str = verbatim!("main");

/// Which buffers are helped.
#[derive(Default)]
pub(crate) struct SqlAssist {
    /// Kept per frame, as a provider's trigger characters are asked for while
    /// the app is being updated, out of reach of the workbench.
    buffers: RefCell<HashSet<BufferId>>,
}

impl SqlAssist {
    /// Whether `buffer` is helped.
    pub(crate) fn covers(&self, buffer: BufferId) -> bool {
        self.buffers.borrow().contains(&buffer)
    }

    /// Follows the open editors: run each frame.
    pub(crate) fn sync(&self, workbench: &Workbench, editors: &[Entity<EditorView>], cx: &App) {
        let mut buffers = self.buffers.borrow_mut();
        buffers.clear();
        if workbench.is_remote(cx) {
            return;
        }
        let mut others = Vec::new();
        for editor in editors {
            let id = editor.read(cx).model().buffer().id();
            if workbench.is_sql_editor(editor, cx) {
                buffers.insert(id);
            } else {
                others.push(id);
            }
        }
        for id in others {
            buffers.remove(&id);
        }
    }
}

/// What to offer at byte `offset` of `buffer` at `version`, from the schema
/// of its file's connection: `None` where nothing goes, or with no
/// connection. Read as an editor shows the buffer now, which an edit since
/// that reached before `offset` makes `None`.
pub(crate) fn sql_completions(
    workbench: &WeakEntity<Workbench>,
    cx: &mut App,
    buffer: BufferId,
    version: Version,
    offset: usize,
) -> Option<CompletionList> {
    let workbench = workbench.upgrade()?;
    let editors = workbench.read(cx).open_editors(cx);
    let editor = editors.into_iter().find(|editor| {
        let snapshot = editor.read(cx).model().snapshot();
        snapshot.id() == buffer
            && snapshot.version() >= version
            && snapshot.oldest_version() <= version
    })?;
    let text = {
        let snapshot = editor.read(cx).model().snapshot();
        // Then `offset`, and the text before it, are as they were.
        let untouched = (snapshot.edits_since(version))
            .flat_map(|batch| batch.iter())
            .all(|edit| edit.old.start >= offset);
        untouched.then(|| snapshot.text().to_string())?
    };
    let statement = fe_db::statement_at(&text, offset, Dialect::Sqlite)?;
    let start = statement.range.start;
    let statement = statement.text(&text);
    let context = fe_db::completion_context(statement, offset - start, Dialect::Sqlite);
    if context == CompletionContext::None {
        return None;
    }
    let connection = workbench.update(cx, |workbench, cx| workbench.sql_connection(&editor, cx))?;
    let store = databases_store::store(cx);
    let items = store.read(cx).schema(&connection.id).map(|schema| {
        let mut items = items(schema, statement, context);
        for item in &mut items {
            item.edit.0 = item.edit.0.start + start..item.edit.0.end + start;
        }
        items
    });
    match items {
        Some(items) => Some(CompletionList {
            items,
            is_incomplete: false,
        }),
        None => {
            store.update(cx, |store, cx| store.load(&connection.id, cx));
            Some(CompletionList {
                items: Vec::new(),
                is_incomplete: true,
            })
        }
    }
}

/// What `context` offers from `schema`, in `statement`'s bytes.
fn items(schema: &Schema, statement: &str, context: CompletionContext) -> Vec<CompletionItem> {
    match context {
        CompletionContext::Relations { prefix } => {
            // `schema.` typed: every name qualified, to match it.
            let qualified = statement[prefix.clone()].contains('.');
            relation_items(schema, prefix, qualified)
        }
        CompletionContext::ColumnsOf { qualifier, prefix } => {
            let relations = fe_db::relations(statement, Dialect::Sqlite);
            let named = (relations.iter().find(|r| r.is_aliased(&qualifier)))
                .or_else(|| {
                    (relations.iter())
                        .find(|r| r.alias.is_none() && r.name.eq_ignore_ascii_case(&qualifier))
                })
                .cloned()
                // A table the statement doesn't name yet.
                .unwrap_or(RelationRef {
                    schema: None,
                    name: qualifier,
                    alias: None,
                });
            let Some(table) = find(schema, &named) else {
                return Vec::new();
            };
            (table.columns.iter())
                .map(|column| column_item(column, None, prefix.clone()))
                .collect()
        }
        CompletionContext::Columns { relations, prefix } => {
            column_items(schema, &relations, prefix)
        }
        CompletionContext::None => Vec::new(),
    }
}

/// Every table and view, replacing `range`; all qualified with their
/// schema if `qualified`, else those outside `main`.
fn relation_items(schema: &Schema, range: Range<usize>, qualified: bool) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for db in &schema.databases {
        let qualify = qualified || db.name != MAIN;
        let tables = (db.tables.iter().map(|table| (table, false)))
            .chain(db.views.iter().map(|view| (view, true)));
        for (table, view) in tables {
            let (label, text) = match qualify {
                true => (
                    format!("{}.{}", db.name, table.name),
                    format!(
                        "{}.{}",
                        fe_db::identifier(&db.name),
                        fe_db::identifier(&table.name)
                    ),
                ),
                false => (
                    table.name.clone(),
                    fe_db::identifier(&table.name).into_owned(),
                ),
            };
            items.push(CompletionItem {
                label,
                ..relation_item(table, view, (range.clone(), text))
            });
        }
    }
    items
}

/// An item for `table`, a view if `view`, that makes `edit`.
fn relation_item(table: &Table, view: bool, edit: (Range<usize>, String)) -> CompletionItem {
    let count = table.columns.len();
    let (kind, detail) = match view {
        true => (
            CompletionItemKind::INTERFACE,
            tr!("workbench-sql-completion-view", count = count),
        ),
        false => (
            CompletionItemKind::CLASS,
            tr!("workbench-sql-completion-table", count = count),
        ),
    };
    CompletionItem {
        label: table.name.clone(),
        kind: Some(fe_lsp::kind_label(kind).to_string()),
        detail: Some(detail.to_string()),
        documentation: documentation(&table.columns),
        group: GROUP,
        edit,
        ..CompletionItem::default()
    }
}

/// The columns of each of `relations` in `schema`, a name two share
/// qualified by each one's alias or name; then the relations, by those.
fn column_items(
    schema: &Schema,
    relations: &[RelationRef],
    range: Range<usize>,
) -> Vec<CompletionItem> {
    let found: Vec<(&RelationRef, &Table, bool)> = (relations.iter())
        .filter_map(|relation| {
            let (table, view) = find_kind(schema, relation)?;
            Some((relation, table, view))
        })
        .collect();
    let shared = |name: &str| {
        (found.iter())
            .filter(|(_, table, _)| {
                (table.columns.iter()).any(|column| column.name.eq_ignore_ascii_case(name))
            })
            .count()
            > 1
    };
    let mut items = Vec::new();
    for (relation, table, _) in &found {
        let qualifier = relation.alias.as_deref().unwrap_or(&relation.name);
        for column in &table.columns {
            let qualify = shared(&column.name).then_some(qualifier);
            items.push(column_item(column, qualify, range.clone()));
        }
    }
    for (relation, table, view) in &found {
        let qualifier = relation.alias.as_deref().unwrap_or(&relation.name);
        let edit = (range.clone(), fe_db::identifier(qualifier).into_owned());
        let mut item = relation_item(table, *view, edit);
        item.label = qualifier.to_owned();
        // After the columns, which come first by their sort text.
        item.sort_text = Some(format!("1{qualifier}"));
        if relation.alias.is_some() {
            item.label_detail = Some(format!(" {}", table.name));
        }
        items.push(item);
    }
    items
}

/// An item for `column`, qualified by `qualifier` if given.
fn column_item(
    column: &ColumnInfo,
    qualifier: Option<&str>,
    range: Range<usize>,
) -> CompletionItem {
    let (label, text) = match qualifier {
        Some(qualifier) => (
            format!("{qualifier}.{}", column.name),
            format!(
                "{}.{}",
                fe_db::identifier(qualifier),
                fe_db::identifier(&column.name)
            ),
        ),
        None => (
            column.name.clone(),
            fe_db::identifier(&column.name).into_owned(),
        ),
    };
    CompletionItem {
        sort_text: Some(format!("0{label}")),
        label,
        kind: Some(fe_lsp::kind_label(CompletionItemKind::FIELD).to_string()),
        detail: column_detail(column),
        group: GROUP,
        edit: (range, text),
        ..CompletionItem::default()
    }
}

/// A column's type as declared, and `PK` if it's in the primary key.
fn column_detail(column: &ColumnInfo) -> Option<String> {
    let key = (column.primary_key > 0).then_some(verbatim!("PK"));
    let parts: Vec<&str> = [Some(column.decl_type.as_str()), key]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// A table's columns with their details, one a line, as code.
fn documentation(columns: &[ColumnInfo]) -> Option<String> {
    let lines: Vec<String> = (columns.iter())
        .map(|column| match column_detail(column) {
            Some(detail) => [column.name.as_str(), &detail].join(" "),
            None => column.name.clone(),
        })
        .collect();
    (!lines.is_empty()).then(|| format!("```\n{}\n```", lines.join("\n")))
}

/// The table or view `relation` names in `schema`.
fn find<'a>(schema: &'a Schema, relation: &RelationRef) -> Option<&'a Table> {
    find_kind(schema, relation).map(|(table, _)| table)
}

/// The table or view `relation` names in `schema`, and whether it's a view:
/// in its schema, or with none, as SQLite looks, `temp`, then `main`, then
/// the attached ones. Names are compared ASCII case ignored, as SQLite does.
fn find_kind<'a>(schema: &'a Schema, relation: &RelationRef) -> Option<(&'a Table, bool)> {
    let rank = |name: &str| match name {
        "temp" => 0,
        MAIN => 1,
        _ => 2,
    };
    let mut dbs: Vec<_> = (schema.databases.iter())
        .filter(|db| {
            (relation.schema.as_deref()).is_none_or(|schema| db.name.eq_ignore_ascii_case(schema))
        })
        .collect();
    dbs.sort_by_key(|db| rank(&db.name));
    dbs.into_iter().find_map(|db| {
        let named = |table: &&Table| table.name.eq_ignore_ascii_case(&relation.name);
        (db.tables.iter().find(named).map(|table| (table, false)))
            .or_else(|| db.views.iter().find(named).map(|view| (view, true)))
    })
}
