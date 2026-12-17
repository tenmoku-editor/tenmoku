//! The view a tab's editor can show in its place: its Markdown preview
//! (`markdown.toggle_preview`) or its CSV table (`csv.toggle_table`). The
//! editor stays the tab's item, so the tab's title, dirty mark, saves,
//! closes and saved layouts are the editor's; the view in its place isn't
//! a pane item there, and isn't kept in a layout.
//!
//! [`set_in_place`] keeps each editor's view here, by editor, so it stays
//! with the editor as its tab moves to another pane ([`crate::pane::Tab`]
//! reads it back), and drops it with the editor.

use std::collections::HashMap;

use fe_command::{CommandMeta, ContextPredicate};
use fe_gpui::EditorView;
use gpui::{AnyView, App, Entity, EntityId, FocusHandle, Focusable as _, Global, Subscription};
use kiln_l10n::verbatim;
use kiln_shell::ItemHandle;

use crate::{
    csv_table_view::{CSV_TABLE_CONTEXT, CsvTableView},
    workbench_commands::markdown_preview::{MARKDOWN_PREVIEW_CONTEXT, MarkdownPreview},
};

/// What shows in an editor's place.
#[derive(Clone, PartialEq)]
pub(crate) enum InPlaceView {
    Markdown(Entity<MarkdownPreview>),
    Table(Entity<CsvTableView>),
}

/// Which kind of view an editor can show in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InPlaceKind {
    Markdown,
    Table,
}

impl InPlaceView {
    pub(crate) fn kind(&self) -> InPlaceKind {
        match self {
            InPlaceView::Markdown(_) => InPlaceKind::Markdown,
            InPlaceView::Table(_) => InPlaceKind::Table,
        }
    }

    pub(crate) fn markdown(&self) -> Option<&Entity<MarkdownPreview>> {
        match self {
            InPlaceView::Markdown(preview) => Some(preview),
            InPlaceView::Table(_) => None,
        }
    }

    pub(crate) fn table(&self) -> Option<&Entity<CsvTableView>> {
        match self {
            InPlaceView::Table(table) => Some(table),
            InPlaceView::Markdown(_) => None,
        }
    }

    /// The view as kiln-shell holds items, for a split to copy.
    pub(crate) fn item(&self) -> &dyn ItemHandle {
        match self {
            InPlaceView::Markdown(preview) => preview,
            InPlaceView::Table(table) => table,
        }
    }

    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            InPlaceView::Markdown(preview) => preview.focus_handle(cx),
            InPlaceView::Table(table) => table.focus_handle(cx),
        }
    }

    /// The key context the pane draws the view in, where its toggle and
    /// Save apply.
    pub(crate) fn key_context(&self) -> &'static str {
        match self {
            InPlaceView::Markdown(_) => MARKDOWN_PREVIEW_CONTEXT,
            InPlaceView::Table(_) => CSV_TABLE_CONTEXT,
        }
    }

    pub(crate) fn view(&self) -> AnyView {
        match self {
            InPlaceView::Markdown(preview) => preview.clone().into(),
            InPlaceView::Table(table) => table.clone().into(),
        }
    }
}

/// The views shown in their editors' places, by editor: kept as the
/// editor's tab moves to another pane, and dropped with the editor.
#[derive(Default)]
struct InPlace(HashMap<EntityId, (InPlaceView, Subscription)>);

impl Global for InPlace {}

/// The view shown in `editor`'s place, if one is.
pub(crate) fn in_place<'a>(editor: &Entity<EditorView>, cx: &'a App) -> Option<&'a InPlaceView> {
    let shown = cx.try_global::<InPlace>()?;
    shown.0.get(&editor.entity_id()).map(|(view, _)| view)
}

/// Shows `view` in `editor`'s place, or with `None` the editor.
pub(crate) fn set_in_place(editor: &Entity<EditorView>, view: Option<InPlaceView>, cx: &mut App) {
    let id = editor.entity_id();
    let entry = view.map(|view| {
        let released = cx.observe_release(editor, move |_, cx| {
            if cx.has_global::<InPlace>() {
                cx.global_mut::<InPlace>().0.remove(&id);
            }
        });
        (view, released)
    });
    let shown = &mut cx.default_global::<InPlace>().0;
    match entry {
        Some(entry) => shown.insert(id, entry),
        None => shown.remove(&id),
    };
}

/// The editor's Save, listed by the palette in a view shown in its
/// editor's place too, where the view saves the editor's file: no other
/// editor command applies there.
pub(crate) fn palette_commands() -> Vec<CommandMeta> {
    let either = [MARKDOWN_PREVIEW_CONTEXT, CSV_TABLE_CONTEXT].join(verbatim!(" || "));
    let in_place = ContextPredicate::parse(&either).expect("the views' contexts parse");
    (fe_gpui::commands::command_list().into_iter())
        .filter(|meta| meta.id.as_str() == "editor.save")
        .map(|meta| CommandMeta {
            context: Some(in_place.clone()),
            ..meta
        })
        .collect()
}
