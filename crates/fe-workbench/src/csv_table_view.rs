//! The CSV and TSV table view: a read-only grid of a csv or tsv editor's
//! records, sortable and filterable, beside the file, as the Markdown
//! preview sits beside its source. Sorting and filtering happen here, never
//! in the text, which stays as it is.
//!
//! - **Opening.** `csv.show_table_to_side` opens it in the pane to the
//!   right of a csv or tsv editor's, split off if there's none, focusing
//!   the grid. A view of the same source already there is shown instead.
//!   It follows only its own source and keeps its last table once the
//!   source closes. It has no path and isn't kept in saved layouts.
//! - **In the editor's place.** `csv.toggle_table`, and the tab bar's
//!   button for it, shows the view in the source's own tab, in the
//!   editor's place, and the text again, as the Markdown preview toggles
//!   ([`crate::in_place`]). The tab stays the editor's: its title, dirty
//!   mark, saves and closes. Showing the text selects the focused cell's
//!   field.
//! - **Reading.** The records are read with [`csv_records::records`] on
//!   the background executor, at once, and again once the source's edits
//!   have been quiet for [`DELAY`], or at once when the source turns from
//!   csv to tsv or back. Over [`MAX_RECORDS`] records, the first
//!   [`MAX_RECORDS`] show, with a note.
//! - **The grid** is a [`DataTable`] of [`CsvRows`]: a leading column
//!   gives each record's line in the file; then a column a field, as wide
//!   as its widest cell (measured with [`csv_records::display_width`]), a
//!   wider cell ending in an ellipsis with its full text as its tooltip.
//!   Columns take the editor's rainbow column colours ([`RAINBOW`]). Its
//!   keys and its names to assistive technology are the table's.
//! - **Header.** The first record names the columns, pinned over the grid,
//!   unless First Row Is Header is unchecked: then they're 1, 2, 3.
//! - **Sorting.** A click on a column's header sorts by it ascending, then
//!   descending, then not: stably, numerically ([`Number`], exactly) when
//!   every non-empty cell is a number, else case-insensitively in natural
//!   order ([`natural`]), empty cells last either way.
//! - **Filtering.** The toolbar's field keeps the rows with a cell holding
//!   its text, ignoring case; the toolbar counts them. Sorting and the
//!   filter outlast the source's edits. secondary-f focuses it.
//! - **Back to the text.** A double click on a cell, or Enter on the
//!   focused one, selects its field in the source editor, scrolled to and
//!   focused, showing the text if the table shows in its place: where the
//!   field is now, if the text has changed since the table was read.
//!
//! [`MAX_RECORDS`]: crate::csv_table::MAX_RECORDS

use std::{
    cmp::Ordering,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fe_buffer::{Bias, Version};
use fe_gpui::{ActivePalette, EditorTheme, EditorView};
use fe_syntax::Highlight;
use fe_ui::{
    Checkbox, DataTable, DataTableEvent, SortState, TableCell, TableLook, TableModel, TextField,
    TextFieldEvent,
};
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Task, WeakEntity, Window, div, px,
};
use kiln::Cx;
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{PaneItem, PaneView as _};

use crate::{
    Direction, Pane, Workbench, csv_records,
    csv_table::{Kind, MAX_RECORDS},
    in_place::InPlaceView,
    pane::file_name,
    pane_group::Destination,
    test_commands::on_workbench,
};

/// How long the source's edits must be quiet before the table is read
/// again.
pub(crate) const DELAY: Duration = Duration::from_millis(150);

/// The highlights `csv.scm` gives columns 0 to 15, cycling: column `k`
/// takes `RAINBOW[k % 8]`, and from column 16 on the text's own colour.
const RAINBOW: [&str; 8] = [
    verbatim!("keyword"),
    verbatim!("string"),
    verbatim!("number"),
    verbatim!("function"),
    verbatim!("type"),
    verbatim!("constant"),
    verbatim!("property"),
    verbatim!("variable.parameter"),
];

/// The key context of a table shown in its editor's place, where
/// [`TOGGLE_TABLE`] applies as it does in a csv or tsv editor.
pub(crate) const CSV_TABLE_CONTEXT: &str = verbatim!("csv_table");

/// Shows a csv or tsv tab's table in its editor's place, or its text.
pub(crate) const TOGGLE_TABLE: &str = verbatim!("csv.toggle_table");

/// Opens a csv or tsv editor's table in the pane to its right.
pub(crate) const SHOW_TABLE_TO_SIDE: &str = verbatim!("csv.show_table_to_side");

/// How many columns take a [`RAINBOW`] colour.
const RAINBOW_COLUMNS: usize = 16;

/// The commands' declaration: `Workbench`'s one `#[kiln::command]` block is
/// `workbench_commands.rs`'s, so this is declared here, on a type no
/// element attaches, and [`init`]'s listener runs it on the window's
/// workbench, as `path_commands::init`'s do.
#[allow(dead_code)]
struct CsvTableCommands;

#[kiln::command(context = "editor && csv")]
#[allow(dead_code)]
impl CsvTableCommands {
    /// CSV: Open Table View to the Side
    ///
    /// Opens a read-only grid of the active csv or tsv file's records,
    /// sortable by a header click and filtered by a search field, in the
    /// pane to the right (`csv_table_view.rs`).
    #[command(id = "csv.show_table_to_side", context = "editor && csv")]
    fn show_table_to_side(&mut self, _: &mut Cx<Self>) {}
}

/// Handles the command.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &ShowTableToSide, cx| {
        on_workbench(cx, |workbench, window, cx| {
            workbench.open_csv_table(window, cx)
        });
    });
}

/// A file's records, as the grid shows them.
#[derive(Debug, Default)]
pub(crate) struct Sheet {
    /// The first [`MAX_RECORDS`] records, and one more for a header.
    records: Vec<Record>,
    /// How many records the file has.
    total: usize,
    /// The most fields a record has.
    columns: usize,
}

/// One record, read.
#[derive(Debug)]
struct Record {
    /// Its first line in the file, from 1.
    line: u32,
    /// Each field's value ([`csv_records::unquote`]).
    cells: Vec<SharedString>,
    /// Each field's bytes in the text it was read from.
    fields: Vec<Range<usize>>,
    /// Its cells lowercased, each after a NUL, for the filter: a typed
    /// filter has no NUL, so never matches across two cells.
    haystack: String,
}

impl Sheet {
    /// The records of `text`, split on `separator`.
    fn read(text: &str, separator: u8) -> Self {
        let found = csv_records::records(text, separator);
        let total = found.len();
        let mut columns = 0;
        let records = (found.into_iter().take(MAX_RECORDS + 1))
            .map(|record| {
                let cells: Vec<SharedString> = (record.fields.iter())
                    .map(|field| {
                        csv_records::unquote(&text[field.clone()])
                            .into_owned()
                            .into()
                    })
                    .collect();
                columns = columns.max(cells.len());
                let mut haystack = String::new();
                for cell in &cells {
                    haystack.push('\0');
                    haystack.push_str(&cell.to_lowercase());
                }
                Record {
                    line: record.rows.start + 1,
                    cells,
                    fields: record.fields,
                    haystack,
                }
            })
            .collect();
        Self {
            records,
            total,
            columns,
        }
    }

    /// Column `column`'s name: the header's cell (with `header`), or its
    /// number.
    fn column_name(&self, header: bool, column: usize) -> SharedString {
        let named = header
            .then(|| self.records.first()?.cells.get(column).cloned())
            .flatten()
            .filter(|name| !name.is_empty());
        named.unwrap_or_else(|| (column + 1).to_string().into())
    }
}

/// A text the sheet was read from: the source buffer's version and the
/// separator it was split on.
type Read = (Version, u8);

/// The grid's rows: the records shown, as the view's [`DataTable`] draws
/// them.
pub(crate) struct CsvRows {
    sheet: Arc<Sheet>,
    /// The records shown, by index in the sheet, in order.
    rows: Arc<[usize]>,
    /// Whether the first record names the columns.
    header: bool,
    /// The first [`RAINBOW_COLUMNS`] columns' colours.
    colors: Arc<[Hsla]>,
    /// The table's name: the tab's title.
    title: SharedString,
}

impl TableModel for CsvRows {
    fn column_count(&self) -> usize {
        self.sheet.columns
    }

    fn header(&self, column: usize) -> SharedString {
        self.sheet.column_name(self.header, column)
    }

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, row: usize, column: usize) -> TableCell {
        let text = (self.rows.get(row))
            .and_then(|&record| self.sheet.records.get(record)?.cells.get(column).cloned())
            .unwrap_or_default();
        TableCell::new(text)
    }

    /// Its rainbow colour, or the text's from column 16 on.
    fn column_color(&self, column: usize, _: &App) -> Option<Hsla> {
        self.colors.get(column).copied()
    }

    /// The record's line in the file.
    fn row_label(&self, row: usize) -> Option<SharedString> {
        let record = self.sheet.records.get(*self.rows.get(row)?)?;
        Some(record.line.to_string().into())
    }

    fn row_labels_heading(&self) -> Option<SharedString> {
        Some(tr!("workbench-csv-table-line"))
    }

    /// Wide characters take two columns, a composed emoji two in all.
    fn text_width(&self, text: &str) -> usize {
        csv_records::display_width(text)
    }

    fn accessible_name(&self, _: &App) -> SharedString {
        self.title.clone()
    }
}

/// The table view of a csv or tsv editor, as a pane item. See the module's
/// docs.
pub(crate) struct CsvTableView {
    source: WeakEntity<EditorView>,
    /// To select a field in the source, from the pane it's in.
    workbench: WeakEntity<Workbench>,
    /// The source's file as of its last change; `None` while untitled.
    path: Option<PathBuf>,
    /// What separates the source's fields, as of its last change.
    separator: u8,
    /// The source's font and colours as of its last change.
    source_theme: EditorTheme,
    /// [`CsvTableView::source_theme`] in the active palette's colours
    /// ([`themed`]): what the grid is drawn in.
    theme: EditorTheme,
    sheet: Arc<Sheet>,
    /// The text being read, or shown once read.
    version: Option<Read>,
    /// The text the sheet is of.
    shown: Option<Read>,
    /// The wait for edits to settle and the read after it.
    read: Task<()>,
    /// Whether the first record names the columns.
    header: bool,
    sort: Option<(usize, SortState)>,
    /// The records shown, by index in the sheet, in order.
    rows: Arc<[usize]>,
    table: Entity<DataTable<CsvRows>>,
    filter: Entity<TextField>,
    _subscriptions: Vec<Subscription>,
}

/// What a view starts out showing.
struct Start {
    source: WeakEntity<EditorView>,
    path: Option<PathBuf>,
    separator: u8,
    theme: EditorTheme,
    sheet: Arc<Sheet>,
    /// The text `sheet` is of; `None` to read it.
    shown: Option<Read>,
    header: bool,
}

impl CsvTableView {
    fn new(
        start: Start,
        workbench: &Entity<Workbench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Start {
            source,
            path,
            separator,
            theme,
            sheet,
            shown,
            header,
        } = start;
        let filter = cx.new(|cx| {
            TextField::new(window, cx)
                .placeholder(text!("workbench-csv-table-filter"))
                .name(tr!("workbench-csv-table-filter"))
        });
        let shown_theme = themed(&theme, cx);
        let model = CsvRows {
            sheet: sheet.clone(),
            rows: Arc::from([]),
            header,
            colors: rainbow(&shown_theme),
            title: SharedString::default(),
        };
        let table = cx.new(|cx| {
            let mut table = DataTable::new(verbatim!("csv-table"), model, cx);
            table.set_look(look(&shown_theme), cx);
            table
        });
        let mut subscriptions = vec![
            cx.subscribe_in(&filter, window, |this, _, event, window, cx| match event {
                TextFieldEvent::Changed => this.refresh(false, cx),
                TextFieldEvent::Submitted => window.focus(&this.table.focus_handle(cx), cx),
                TextFieldEvent::Focused | TextFieldEvent::Blurred => {}
            }),
            cx.subscribe_in(&table, window, Self::table_event),
            cx.observe_global::<ActivePalette>(|this, cx| {
                this.theme = themed(&this.source_theme, cx);
                this.restyle(cx);
            }),
        ];
        let open = source.upgrade();
        if let Some(open) = &open {
            subscriptions.push(cx.observe(open, Self::source_changed));
        }
        let mut this = Self {
            source,
            workbench: workbench.downgrade(),
            path,
            separator,
            theme: shown_theme,
            source_theme: theme,
            sheet,
            version: shown,
            shown,
            read: Task::ready(()),
            header,
            sort: None,
            rows: Arc::from([]),
            table,
            filter,
            _subscriptions: subscriptions,
        };
        this.refresh(true, cx);
        if let Some(open) = open {
            this.source_changed(open, cx);
        }
        this
    }

    /// Follows the source's file, theme and kind, and reads its records
    /// again [`DELAY`] after its buffer last changed, at once the first
    /// time or when its separator changed.
    fn source_changed(&mut self, source: Entity<EditorView>, cx: &mut Context<Self>) {
        let editor = source.read(cx);
        let path = editor.model().path().map(Path::to_owned);
        let kind = Kind::of(editor);
        let theme = (*editor.theme() != self.source_theme).then(|| editor.theme().clone());
        let (version, text) = {
            let buffer = editor.model().buffer();
            (buffer.version(), buffer.text().clone())
        };
        if let Some(kind) = kind {
            self.separator = kind.separator();
        }
        if let Some(theme) = theme {
            self.theme = themed(&theme, cx);
            self.source_theme = theme;
            self.restyle(cx);
        }
        if path != self.path {
            self.path = path;
            self.refresh(false, cx);
        }
        let read = (version, self.separator);
        if self.version == Some(read) {
            return;
        }
        // Waits for edits to settle; a new separator alone is read at once.
        let delay = match self.version {
            Some((was, _)) if was != version => DELAY,
            _ => Duration::ZERO,
        };
        self.version = Some(read);
        let separator = self.separator;
        self.read = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let sheet =
                cx.background_spawn(async move { Sheet::read(&text.to_string(), separator) });
            let sheet = Arc::new(sheet.await);
            this.update(cx, |this, cx| {
                if this.version == Some(read) {
                    this.shown = Some(read);
                    this.sheet = sheet;
                    this.refresh(true, cx);
                }
            })
            .ok();
        });
    }

    /// The records the grid has, by index in the sheet: all but a header,
    /// at most [`MAX_RECORDS`].
    fn body(&self) -> Range<usize> {
        let start = usize::from(self.header).min(self.sheet.records.len());
        start..self.sheet.records.len().min(start + MAX_RECORDS)
    }

    /// Works out the rows shown, filtered and sorted, from the sheet, and
    /// gives them to the grid: its widths measured afresh if `remeasure`
    /// (for a new sheet or header). The focused cell stays on its record.
    fn refresh(&mut self, remeasure: bool, cx: &mut Context<Self>) {
        let needle = self.filter.read(cx).value().to_lowercase();
        let records = &self.sheet.records;
        let mut rows: Vec<usize> = (self.body())
            .filter(|&ix| needle.is_empty() || records[ix].haystack.contains(&needle))
            .collect();
        if let Some((column, order)) = self.sort {
            let cell = |ix: usize| -> &str {
                (records[ix].cells.get(column)).map_or("", |cell| cell.as_ref())
            };
            // Each record's number, if every cell of the column is one.
            let numbers: Option<Vec<Option<Number>>> = (self.body())
                .all(|ix| Number::cell(cell(ix)).is_some())
                .then(|| {
                    (0..records.len())
                        .map(|ix| Number::cell(cell(ix)).flatten())
                        .collect()
                });
            rows.sort_by(|&a, &b| {
                let (x, y) = (cell(a), cell(b));
                let empty = x.trim().is_empty().cmp(&y.trim().is_empty());
                if empty != Ordering::Equal {
                    return empty;
                }
                let ordering = match &numbers {
                    Some(numbers) => numbers[a].cmp(&numbers[b]),
                    None => natural(x, y),
                };
                match order {
                    SortState::Ascending => ordering,
                    SortState::Descending => ordering.reverse(),
                }
            });
        }
        self.rows = rows.into();
        let model = self.model(cx);
        self.table.update(cx, |table, cx| {
            let was = table.model().rows.clone();
            let focused = (table.focused_cell()).and_then(|(row, column)| {
                let record = was.get(row)?;
                let row = model.rows.iter().position(|ix| ix == record)?;
                Some((row, column))
            });
            if remeasure {
                table.set_model(model, cx);
            } else {
                *table.model_mut() = model;
                table.model_changed(cx);
            }
            table.set_focused_cell(focused, cx);
        });
        cx.notify();
    }

    /// The grid's rows, as of the view's sheet, rows and theme.
    fn model(&self, cx: &App) -> CsvRows {
        CsvRows {
            sheet: self.sheet.clone(),
            rows: self.rows.clone(),
            header: self.header,
            colors: rainbow(&self.theme),
            title: self.tab_title(cx),
        }
    }

    /// Draws the grid in the theme's font and colours.
    fn restyle(&mut self, cx: &mut Context<Self>) {
        let look = look(&self.theme);
        let colors = rainbow(&self.theme);
        self.table.update(cx, |table, cx| {
            table.set_look(look, cx);
            table.model_mut().colors = colors;
            cx.notify();
        });
        cx.notify();
    }

    fn table_event(
        &mut self,
        _: &Entity<DataTable<CsvRows>>,
        event: &DataTableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            DataTableEvent::HeaderClicked(column) => self.cycle_sort(column, cx),
            DataTableEvent::CellActivated { row, column } => {
                if let Some(&record) = self.rows.get(row) {
                    self.go_to_text(record, column, window, cx);
                }
            }
            DataTableEvent::FocusMoved { .. } | DataTableEvent::NearEnd => {}
            DataTableEvent::CellEdited { .. } => {}
        }
    }

    /// Sorts by `column` ascending, then descending, then not.
    fn cycle_sort(&mut self, column: usize, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            Some((sorted, SortState::Ascending)) if sorted == column => {
                Some((column, SortState::Descending))
            }
            Some((sorted, SortState::Descending)) if sorted == column => None,
            _ => Some((column, SortState::Ascending)),
        };
        let sort = self.sort;
        self.table.update(cx, |table, cx| table.set_sort(sort, cx));
        self.refresh(false, cx);
    }

    fn set_header(&mut self, header: bool, cx: &mut Context<Self>) {
        self.header = header;
        self.refresh(true, cx);
    }

    /// The bytes of the field of `record`, column `column`, in the text
    /// the sheet was read from, and that text's version.
    fn field(&self, record: usize, column: usize) -> Option<(Range<usize>, Version)> {
        let (read, _) = self.shown?;
        let record = self.sheet.records.get(record)?;
        let range = (record.fields.get(column).cloned()).or_else(|| {
            // A cell past a short record's last field: where it ends.
            let end = record.fields.last()?.end;
            Some(end..end)
        })?;
        Some((range, read))
    }

    /// The focused cell's field in the source's text now, carried over the
    /// edits made since the sheet was read; `None` with no cell focused, or
    /// if the edits took it.
    pub(crate) fn focused_field(&self, cx: &App) -> Option<Range<usize>> {
        let (row, column) = self.table.read(cx).focused_cell()?;
        let (range, read) = self.field(*self.rows.get(row)?, column)?;
        carried(&self.source.upgrade()?, range, read, cx)
    }

    /// Selects the field of `record`, column `column`, in the source
    /// editor, scrolled to and focused: carried over the edits made since
    /// the sheet was read, or nothing if they took it.
    fn go_to_text(
        &mut self,
        record: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.source.upgrade() else {
            log::info!("the table's source is closed");
            return;
        };
        let Some((range, read)) = self.field(record, column) else {
            return;
        };
        let workbench = self.workbench.clone();
        window.defer(cx, move |window, cx| {
            let Some(range) = carried(&source, range, read, cx) else {
                log::info!("the field has since been edited away");
                return;
            };
            workbench
                .update(cx, |workbench, cx| {
                    workbench.reveal_csv_field(&source, range, window, cx)
                })
                .ok();
        });
    }

    /// secondary-f focuses the filter; the grid's keys are its own.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.secondary() && !m.alt && !m.shift && keystroke.key == "f" {
            window.focus(&self.filter.focus_handle(cx), cx);
            cx.stop_propagation();
        }
    }

    /// The toolbar's count: `2 of 5 rows`.
    pub(crate) fn count(&self) -> SharedString {
        let total = self.body().len();
        tr!(
            "workbench-csv-table-rows",
            shown = grouped(self.rows.len()),
            total = grouped(total),
            count = total
        )
    }

    /// The toolbar: First Row Is Header, the filter and the count.
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ui = fe_ui::ui_theme(cx);
        let count = self.count();
        let records = self.sheet.total.saturating_sub(usize::from(self.header));
        let capped = (records > MAX_RECORDS).then(|| {
            tr!(
                "workbench-csv-table-capped",
                shown = grouped(MAX_RECORDS),
                total = grouped(records)
            )
        });
        let view = cx.entity().downgrade();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(ui.border)
            .bg(ui.panel_background)
            .child(
                Checkbox::new("csv-table-header")
                    .checked(self.header)
                    .label(tr!("workbench-csv-table-header"))
                    .on_change(move |header, _, cx| {
                        view.update(cx, |this, cx| this.set_header(*header, cx))
                            .ok();
                    }),
            )
            .child(div().w(px(240.)).child(self.filter.clone()))
            .child(
                div()
                    .debug_selector(|| "csv-table-count".into())
                    .text_color(ui.muted_text)
                    .child(count),
            )
            .children(capped.map(|note| {
                div()
                    .debug_selector(|| "csv-table-capped".into())
                    .text_color(ui.muted_text)
                    .child(note)
            }))
    }

    #[cfg(test)]
    pub(crate) fn source(&self) -> &WeakEntity<EditorView> {
        &self.source
    }

    #[cfg(test)]
    pub(crate) fn filter(&self) -> &Entity<TextField> {
        &self.filter
    }

    #[cfg(test)]
    pub(crate) fn table(&self) -> &Entity<DataTable<CsvRows>> {
        &self.table
    }

    /// The columns' names, as the header shows them.
    #[cfg(test)]
    pub(crate) fn column_names(&self) -> Vec<String> {
        (0..self.sheet.columns)
            .map(|k| self.sheet.column_name(self.header, k).to_string())
            .collect()
    }

    /// Each row shown, in order: its line and its cells.
    #[cfg(test)]
    pub(crate) fn shown_rows(&self) -> Vec<(u32, Vec<String>)> {
        (self.rows.iter())
            .map(|&ix| {
                let record = &self.sheet.records[ix];
                let cells = record.cells.iter().map(ToString::to_string).collect();
                (record.line, cells)
            })
            .collect()
    }

    /// The source buffer's version the table shows.
    #[cfg(test)]
    pub(crate) fn shown_version(&self) -> Option<Version> {
        self.shown.map(|(version, _)| version)
    }
}

/// `range`, bytes of `source`'s text at `from`, in its text now: `None` if
/// edits since replaced or deleted all of it, or went too far back to
/// follow.
fn carried(
    source: &Entity<EditorView>,
    range: Range<usize>,
    from: Version,
    cx: &App,
) -> Option<Range<usize>> {
    let snapshot = source.read(cx).model().buffer().snapshot();
    if snapshot.version() == from {
        return Some(range);
    }
    if from < snapshot.oldest_version() || from > snapshot.version() {
        return None;
    }
    if !range.is_empty() && !snapshot.survives(range.clone(), from) {
        return None;
    }
    // Text typed at either end of the field stays outside it.
    let start = snapshot.map_offset(range.start, Bias::Right, from);
    let end = snapshot.map_offset(range.end, Bias::Left, from).max(start);
    Some(start..end)
}

/// `theme` in the active palette's colours, where the host has set one
/// ([`fe_gpui::set_editor_palette`]), as the Markdown preview draws.
fn themed(theme: &EditorTheme, cx: &App) -> EditorTheme {
    let mut theme = theme.clone();
    if let Some(ActivePalette(palette)) = cx.try_global::<ActivePalette>() {
        theme.set_colors(palette);
    }
    theme
}

/// The grid's font and colours in `theme`: the editor's font, its line
/// height and some room, its background, and its gutter's colour for the
/// lines.
fn look(theme: &EditorTheme) -> TableLook {
    TableLook {
        font: theme.font(),
        font_size: theme.font_size,
        row_height: (theme.font_size * theme.line_height).round() + px(4.),
        background: theme.background,
        text: theme.foreground,
        muted: theme.gutter_foreground,
    }
}

/// The first [`RAINBOW_COLUMNS`] columns' colours in `theme`: each one's
/// [`RAINBOW`] colour, or the text's.
fn rainbow(theme: &EditorTheme) -> Arc<[Hsla]> {
    (0..RAINBOW_COLUMNS)
        .map(|column| {
            Highlight::from_capture(RAINBOW[column % RAINBOW.len()])
                .and_then(|highlight| theme.syntax_color(highlight))
                .unwrap_or(theme.foreground)
        })
        .collect()
}

/// A cell's number, exactly: its digits, without leading or trailing
/// zeros, and the power of ten its first digit is at, so 2^53 + 1 and
/// 2^53 differ where an `f64` takes them for one. Zero has no digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Number {
    negative: bool,
    /// Where the first digit is: 1 for `1`, 0 for `0.5`, 2 for `1e1`.
    magnitude: i64,
    digits: Vec<u8>,
}

impl Number {
    /// `cell`'s number: `Some(None)` for an empty cell, `None` for one that
    /// isn't a number, as a finite `f64` reads one: `1`, `-2.5`, `.5`,
    /// `1e-3`.
    fn cell(cell: &str) -> Option<Option<Number>> {
        let cell = cell.trim();
        if cell.is_empty() {
            return Some(None);
        }
        let value: f64 = cell.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        Number::parse(cell).map(Some)
    }

    /// `text` in the `f64` syntax, read exactly.
    fn parse(text: &str) -> Option<Number> {
        let (negative, text) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (mantissa, exponent) = match text.find(['e', 'E']) {
            Some(at) => (&text[..at], text[at + 1..].parse::<i64>().ok()?),
            None => (text, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all = || whole.bytes().chain(fraction.bytes());
        if !all().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let mut digits: Vec<u8> = all().map(|byte| byte - b'0').collect();
        let leading = digits.iter().take_while(|&&digit| digit == 0).count();
        digits.drain(..leading);
        while digits.last() == Some(&0) {
            digits.pop();
        }
        let magnitude = (whole.len() as i64 - leading as i64).saturating_add(exponent);
        Some(match digits.is_empty() {
            true => Number {
                negative: false,
                magnitude: 0,
                digits,
            },
            false => Number {
                negative,
                magnitude,
                digits,
            },
        })
    }
}

impl Ord for Number {
    fn cmp(&self, other: &Self) -> Ordering {
        // Negative, zero, positive.
        let sign = |n: &Number| match (n.negative, n.digits.is_empty()) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 2,
        };
        fn size(n: &Number) -> (i64, &[u8]) {
            (n.magnitude, &n.digits)
        }
        match sign(self).cmp(&sign(other)) {
            Ordering::Equal => match sign(self) {
                0 => size(other).cmp(&size(self)),
                _ => size(self).cmp(&size(other)),
            },
            ordering => ordering,
        }
    }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Natural order, ignoring case: runs of digits compare by their value, so
/// `a2` comes before `a10`, and everything else by its lowercase chars.
fn natural(mut a: &str, mut b: &str) -> Ordering {
    loop {
        let (Some(x), Some(y)) = (a.chars().next(), b.chars().next()) else {
            return b.is_empty().cmp(&a.is_empty());
        };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let digits = |text: &str| {
                text.find(|ch: char| !ch.is_ascii_digit())
                    .unwrap_or(text.len())
            };
            let (m, n) = (digits(a), digits(b));
            let (p, q) = (
                a[..m].trim_start_matches('0'),
                b[..n].trim_start_matches('0'),
            );
            let ordering = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if ordering != Ordering::Equal {
                return ordering;
            }
            (a, b) = (&a[m..], &b[n..]);
        } else {
            let ordering = x.to_lowercase().cmp(y.to_lowercase());
            if ordering != Ordering::Equal {
                return ordering;
            }
            (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
        }
    }
}

/// `n` with its thousands grouped: `3,400`.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (k, digit) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Focusable for CsvTableView {
    /// The grid's, so showing the tab focuses it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.table.focus_handle(cx)
    }
}

impl Render for CsvTableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = self.toolbar(cx);
        let ui = fe_ui::ui_theme(cx);
        div()
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(ui.background)
            .text_color(ui.text)
            .text_size(px(13.))
            .child(toolbar)
            .child(
                div()
                    .debug_selector(|| "csv-table-grid".into())
                    .flex_1()
                    .min_h_0()
                    .child(self.table.clone()),
            )
    }
}
impl PaneItem for CsvTableView {
    const KIND: &'static str = "fastedit.csv_table";

    /// `people.csv (Table)`.
    fn tab_title(&self, _: &App) -> SharedString {
        tr!(
            "workbench-csv-table-title",
            name = file_name(self.path.as_deref())
        )
    }

    fn window_title(&self, cx: &App) -> SharedString {
        format!("{} — {}", self.tab_title(cx), fe_config::APP_NAME).into()
    }

    /// The source's file, to tell views with the same title apart. The
    /// view keeps the default `None` [`PaneItem::path`].
    fn tab_path<'a>(&'a self, _: &'a App) -> Option<&'a Path> {
        self.path.as_deref()
    }

    /// A second view of the same source, or of the same last table once
    /// the source has closed.
    fn split(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Self>> {
        let workbench = self.workbench.upgrade()?;
        let start = Start {
            source: self.source.clone(),
            path: self.path.clone(),
            separator: self.separator,
            theme: self.source_theme.clone(),
            sheet: self.sheet.clone(),
            shown: self.shown,
            header: self.header,
        };
        Some(cx.new(|cx| CsvTableView::new(start, &workbench, window, cx)))
    }
}

/// A table view of `source`, which `workbench` shows: to the side, or in
/// the editor's place.
pub(crate) fn new_table(
    source: &Entity<EditorView>,
    kind: Kind,
    workbench: &Entity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<CsvTableView> {
    let editor = source.read(cx);
    let start = Start {
        source: source.downgrade(),
        path: editor.model().path().map(Path::to_owned),
        separator: kind.separator(),
        theme: editor.theme().clone(),
        sheet: Arc::default(),
        shown: None,
        header: true,
    };
    cx.new(|cx| CsvTableView::new(start, workbench, window, cx))
}

impl Workbench {
    /// `csv.show_table_to_side`: opens the active csv or tsv editor's table
    /// view in the pane to its right, split off if there's none, and
    /// focuses its grid. A view of the editor already in that pane is
    /// shown instead. Any other editor is left alone, with a note in the
    /// log.
    pub(crate) fn open_csv_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.active_editor(cx).cloned() else {
            log::info!("no editor to show as a table");
            return;
        };
        let Some(kind) = Kind::of(source.read(cx)) else {
            log::info!("the active editor isn't csv or tsv, so has no table");
            return;
        };
        let pane = self.pane().clone();
        let (side, view) = match self.pane_group(cx).neighbour(&pane, Direction::Right, cx) {
            Some(side) => match table_of(side.read(cx), &source, cx) {
                Some((ix, view)) => {
                    side.update(cx, |side, cx| side.activate(ix, window, cx));
                    (side, view)
                }
                None => {
                    let view = self.new_csv_table(&source, kind, window, cx);
                    side.update(cx, |side, cx| {
                        side.insert_item(Box::new(view.clone()), None, window, cx);
                        cx.notify();
                    });
                    (side, view)
                }
            },
            None => {
                // Into the source's pane unshown, then split off with it, as
                // a tab moved right is.
                let view = self.new_csv_table(&source, kind, window, cx);
                let id = kiln_shell::ItemId(view.entity_id());
                pane.update(cx, |pane, cx| {
                    pane.pane_mut().push(Box::new(view.clone()), cx);
                    pane.items_changed(cx);
                });
                let destination = Destination::Split {
                    pane: pane.clone(),
                    direction: Direction::Right,
                };
                self.workspace().clone().update(cx, |workspace, cx| {
                    workspace.move_tab(&pane, id, destination, window, cx)
                });
                let side = (self.pane_group(cx).neighbour(&pane, Direction::Right, cx))
                    .unwrap_or_else(|| pane.clone());
                (side, view)
            }
        };
        self.activate(side, window, cx);
        window.focus(&view.focus_handle(cx), cx);
    }

    /// `csv.toggle_table`: shows the active csv or tsv tab's table in its
    /// editor's place, focused, or, if it shows, the text again, focused,
    /// with the focused cell's field selected. Any other tab is left alone,
    /// with a note in the log.
    pub(crate) fn toggle_csv_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane().clone();
        let Some(ix) = pane.read(cx).active() else {
            log::info!("no tab to show as a table");
            return;
        };
        let tab = &pane.read(cx).tabs()[ix];
        if let Some((table, source)) = tab.table().cloned().zip(tab.editor().cloned()) {
            let field = table.read(cx).focused_field(cx);
            pane.update(cx, |pane, cx| pane.show_in_place(ix, None, window, cx));
            if let Some(field) = field {
                source.update(cx, |view, cx| view.select_and_reveal(field, cx));
            }
            return;
        }
        let Some(source) = pane.read(cx).active_editor().cloned() else {
            log::info!("no editor to show as a table");
            return;
        };
        let Some(kind) = Kind::of(source.read(cx)) else {
            log::info!("the active editor isn't csv or tsv, so has no table");
            return;
        };
        let view = self.new_csv_table(&source, kind, window, cx);
        pane.update(cx, |pane, cx| {
            pane.show_in_place(ix, Some(InPlaceView::Table(view)), window, cx)
        });
    }

    /// [`new_table`] for this workbench.
    fn new_csv_table(
        &self,
        source: &Entity<EditorView>,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CsvTableView> {
        new_table(source, kind, &cx.entity(), window, cx)
    }

    /// Selects `range` in `source`, in the pane showing it, scrolled to and
    /// focused, its text shown if its table shows in its place.
    fn reveal_csv_field(
        &mut self,
        source: &Entity<EditorView>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = (self.panes(cx).into_iter()).find_map(|pane| {
            let ix = (pane.read(cx).tabs().iter()).position(|tab| tab.editor() == Some(source))?;
            Some((pane, ix))
        });
        let Some((pane, ix)) = found else {
            log::info!("the table's source isn't in a pane");
            return;
        };
        pane.update(cx, |pane, cx| {
            pane.activate(ix, window, cx);
            if pane.tabs()[ix].table().is_some() {
                pane.show_in_place(ix, None, window, cx);
            }
        });
        self.activate(pane, window, cx);
        source.update(cx, |view, cx| view.select_and_reveal(range, cx));
        window.focus(&source.focus_handle(cx), cx);
    }
}

/// The index of `pane`'s table view of `source`, and the view, if it has
/// one.
fn table_of(
    pane: &Pane,
    source: &Entity<EditorView>,
    cx: &App,
) -> Option<(usize, Entity<CsvTableView>)> {
    pane.tabs().iter().enumerate().find_map(|(ix, tab)| {
        let view = tab.item().downcast_ref::<CsvTableView>()?;
        (view.read(cx).source == source.downgrade()).then(|| (ix, view.clone()))
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::{Launch, reassigned_underline::REST};

    #[test]
    fn natural_order_compares_digit_runs_by_value_and_ignores_case() {
        assert_eq!(natural("a2", "a10"), Ordering::Less);
        assert_eq!(natural("A10", "a2"), Ordering::Greater);
        assert_eq!(natural("Bob", "alice"), Ordering::Greater);
        assert_eq!(natural("a", "a1"), Ordering::Less);
        assert_eq!(natural("x007", "x7"), Ordering::Equal);
    }

    #[test]
    fn counts_group_their_thousands() {
        assert_eq!(grouped(5), "5");
        assert_eq!(grouped(3400), "3,400");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn numbers_compare_exactly() {
        let n = |text: &str| Number::parse(text).unwrap();
        // 2^53 + 1 and 2^53, one f64 apart from neither.
        assert!(n("9007199254740993") > n("9007199254740992"));
        assert!(n("-9007199254740993") < n("-9007199254740992"));
        assert_eq!(n("1.0"), n("1"));
        assert_eq!(n("1e3"), n("1000.000"));
        assert_eq!(n("-0"), n("0.0"));
        assert!(n("0.05") < n(".5"));
        assert!(n("-2") < n("-1.5"));
        assert!(n("-1") < n("0") && n("0") < n("1e-9"));
        assert!(n("120") < n("123") && n("12") < n("12.3"));
        assert_eq!(Number::cell(" "), Some(None));
        assert_eq!(Number::cell("x1"), None);
        assert_eq!(Number::cell("1e400"), None, "not a finite number");
    }

    #[test]
    fn composed_emoji_are_measured_as_shown() {
        let rows = CsvRows {
            sheet: Arc::default(),
            rows: Arc::from([]),
            header: true,
            colors: Arc::from([]),
            title: SharedString::default(),
        };
        // Eleven 👩‍💻, two columns each.
        assert_eq!(rows.text_width(&"👩\u{200d}💻".repeat(11)), 22);
        assert_eq!(rows.text_width("a, b"), 4);
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }

    /// Long enough for the language to load and the table to be read.
    fn settle(cx: &mut VisualTestContext) {
        draw(cx);
        for _ in 0..6 {
            cx.executor().advance_clock(REST.max(DELAY));
            cx.run_until_parked();
            draw(cx);
        }
    }

    /// Opens `name` holding `text`, then its table to the side: the
    /// editor and the view.
    fn opened<'a>(
        name: &str,
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        Entity<EditorView>,
        Entity<CsvTableView>,
        &'a mut VisualTestContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        let launch = Launch {
            root: None,
            file: None,
        };
        let (workbench, cx, _) = crate::tests::open(cx, launch);
        crate::tests::csv_opens_as_table::set_open_as_table(&workbench, false, cx);
        let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
        settle(cx);
        let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
        let editor = editor.expect("the file is shown");
        cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
        cx.update(|window, cx| workbench.update(cx, |w, cx| w.open_csv_table(window, cx)));
        settle(cx);
        let view = workbench.read_with(cx, |workbench, cx| {
            (workbench.panes(cx).iter()).find_map(|pane| {
                (pane.read(cx).tabs().iter())
                    .find_map(|tab| tab.item().downcast_ref::<CsvTableView>().cloned())
            })
        });
        (dir, editor, view.expect("a table view"), cx)
    }

    /// Types `text` at `offset` in the focused `editor`.
    fn type_at(editor: &Entity<EditorView>, offset: usize, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
        editor.update(cx, |view, _| view.model_mut().set_cursor(offset));
        cx.simulate_input(text);
        draw(cx);
    }

    fn column(
        view: &Entity<CsvTableView>,
        column: usize,
        cx: &mut VisualTestContext,
    ) -> Vec<String> {
        let rows = view.read_with(cx, |view, _| view.shown_rows());
        (rows.into_iter())
            .map(|(_, cells)| cells[column].clone())
            .collect()
    }

    #[gpui::test]
    fn big_integers_sort_exactly_and_equal_numbers_keep_their_order(cx: &mut TestAppContext) {
        let text = "n,tag\n9007199254740993,a\n9007199254740992,b\n1.0,c\n1,d\n1e0,e\n";
        let (_dir, _editor, view, cx) = opened("ids.csv", text, cx);
        view.update(cx, |view, cx| view.cycle_sort(0, cx));
        assert_eq!(column(&view, 1, cx), ["c", "d", "e", "b", "a"]);
        view.update(cx, |view, cx| view.cycle_sort(0, cx));
        assert_eq!(column(&view, 1, cx), ["a", "b", "c", "d", "e"]);
    }

    #[gpui::test]
    fn turning_csv_to_tsv_reads_the_table_again(cx: &mut TestAppContext) {
        let (_dir, editor, view, cx) = opened("data.csv", "a\tb,c\n1\t2,3\n", cx);
        let names = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.column_names());
        assert_eq!(names(cx), ["a\tb", "c"]);

        // No edit: the separator alone.
        editor.update(cx, |editor, cx| editor.set_language(Some("tsv"), cx));
        settle(cx);
        assert_eq!(names(cx), ["a", "b,c"]);

        // While a read of an edit is waiting.
        type_at(&editor, "a\tb,c\n1\t2,3\n".len(), "4\t5,6\n", cx);
        editor.update(cx, |editor, cx| editor.set_language(Some("csv"), cx));
        settle(cx);
        assert_eq!(names(cx), ["a\tb", "c"]);
        assert_eq!(column(&view, 0, cx), ["1\t2", "4\t5"]);
        let version = editor.read_with(cx, |editor, _| editor.model().buffer().version());
        assert_eq!(
            view.read_with(cx, |view, _| view.shown_version()),
            Some(version)
        );
    }

    #[gpui::test]
    fn enter_finds_the_field_where_it_is_now_before_a_reread(cx: &mut TestAppContext) {
        let text = "name,age\nAlice,30\nBob,10\n";
        let (_dir, editor, view, cx) = opened("people.csv", text, cx);
        let table = view.read_with(cx, |view, _| view.table().clone());
        // Within the delay after an edit before Bob's record.
        type_at(&editor, text.find("Alice").unwrap(), "Zoe,1\n", cx);
        assert_eq!(column(&view, 0, cx), ["Alice", "Bob"], "not read again yet");

        cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
        table.update(cx, |table, cx| table.set_focused_cell(Some((1, 0)), cx));
        cx.simulate_keystrokes("enter");
        draw(cx);
        let now = editor.read_with(cx, |editor, _| editor.model().text().to_string());
        let start = now.find("Bob").unwrap();
        let selected = editor.read_with(cx, |editor, _| editor.model().primary_selection().range);
        assert_eq!(selected, start..start + "Bob".len());

        // A field edited away goes nowhere.
        let alice = now.find("Alice").unwrap();
        editor.update(cx, |editor, cx| {
            editor.select_and_reveal(alice..alice + "Alice,30\n".len(), cx)
        });
        cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
        cx.simulate_keystrokes("backspace");
        draw(cx);
        let before = editor.read_with(cx, |editor, _| editor.model().primary_selection().range);
        cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
        table.update(cx, |table, cx| table.set_focused_cell(Some((0, 0)), cx));
        cx.simulate_keystrokes("enter");
        draw(cx);
        let after = editor.read_with(cx, |editor, _| editor.model().primary_selection().range);
        assert_eq!(after, before);
    }
}
