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
//! - **Reading.** The records are read with [`csv_records::records`] on
//!   the background executor, at once, and again once the source's edits
//!   have been quiet for [`DELAY`]. A leading column gives each record's
//!   line in the file; then a column a field, as wide as its widest cell up
//!   to [`MAX_WIDTH`] display columns, a wider cell ending in an ellipsis
//!   with its full text as its tooltip. Columns take the editor's rainbow
//!   column colours ([`RAINBOW`]). The rows are a `uniform_list`. Over
//!   [`MAX_RECORDS`] records, the first [`MAX_RECORDS`] show, with a note.
//! - **Header.** The first record names the columns, pinned over the grid,
//!   unless First Row Is Header is unchecked: then they're 1, 2, 3.
//! - **Sorting.** A click on a column's header sorts by it ascending, then
//!   descending, then not ([`Order`]): stably, numerically when every
//!   non-empty cell is a number, else case-insensitively in natural order
//!   ([`natural`]), empty cells last either way.
//! - **Filtering.** The toolbar's field keeps the rows with a cell holding
//!   its text, ignoring case; the toolbar counts them. Sorting and the
//!   filter outlast the source's edits.
//! - **Back to the text.** A double click on a cell, or Enter on the
//!   focused one, selects its field in the source editor, scrolled to and
//!   focused.
//! - **Keys.** The arrows move the focused cell, Home and End to its row's
//!   ends, Page Up and Down a page; secondary-f focuses the filter and
//!   secondary-c copies the focused cell's text.
//! - **Assistive technology.** The grid is a table of rows of cells, each
//!   named `<header>: <text>, row <line>`; a column header's name says how
//!   it sorts.
//!
//! [`MAX_WIDTH`]: crate::csv_table::MAX_WIDTH
//! [`MAX_RECORDS`]: crate::csv_table::MAX_RECORDS

use std::{
    cmp::Ordering,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fe_buffer::Version;
use fe_gpui::{ActivePalette, EditorTheme, EditorView};
use fe_syntax::Highlight;
use fe_ui::{Checkbox, NavKey, Role, States, TextField, TextFieldEvent, nav_key, page_rows};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ListHorizontalSizingBehavior, ParentElement as _, Pixels, Point, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    UniformListScrollHandle, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use kiln::Cx;
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{PaneItem, PaneView as _};
use unicode_width::UnicodeWidthChar as _;

use crate::{
    Direction, Pane, Workbench, csv_records,
    csv_table::{Kind, MAX_RECORDS, MAX_WIDTH},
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
    /// Each column's width in display columns, at most [`MAX_WIDTH`].
    widths: Vec<usize>,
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
        let mut widths: Vec<usize> = Vec::new();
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
                if widths.len() < cells.len() {
                    widths.resize(cells.len(), 0);
                }
                let mut haystack = String::new();
                for (column, cell) in cells.iter().enumerate() {
                    widths[column] = widths[column].max(width(cell).min(MAX_WIDTH));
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
            widths,
        }
    }
}

/// How a column sorts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    Ascending,
    Descending,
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
    /// The source buffer's version being read, or shown once read.
    version: Option<Version>,
    /// The source buffer's version the sheet is of.
    shown: Option<Version>,
    /// The wait for edits to settle and the read after it.
    read: Task<()>,
    /// Whether the first record names the columns.
    header: bool,
    sort: Option<(usize, Order)>,
    /// The records shown, by index in the sheet, in order.
    rows: Vec<usize>,
    /// The focused cell: its record, by index in the sheet, and column.
    cell: Option<(usize, usize)>,
    filter: Entity<TextField>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The grid font's advance, as of the last frame.
    advance: Pixels,
    _subscriptions: Vec<Subscription>,
}

/// What a view starts out showing.
struct Start {
    source: WeakEntity<EditorView>,
    path: Option<PathBuf>,
    separator: u8,
    theme: EditorTheme,
    sheet: Arc<Sheet>,
    /// The source buffer's version `sheet` is of; `None` to read it.
    shown: Option<Version>,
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
        let mut subscriptions = vec![
            cx.subscribe_in(&filter, window, |this, _, event, window, cx| match event {
                TextFieldEvent::Changed => this.refresh(cx),
                TextFieldEvent::Submitted => window.focus(&this.focus, cx),
                TextFieldEvent::Focused | TextFieldEvent::Blurred => {}
            }),
            cx.observe_global::<ActivePalette>(|this, cx| {
                this.theme = themed(&this.source_theme, cx);
                cx.notify();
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
            theme: themed(&theme, cx),
            source_theme: theme,
            sheet,
            version: shown,
            shown,
            read: Task::ready(()),
            header,
            sort: None,
            rows: Vec::new(),
            cell: None,
            filter,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            advance: px(8.),
            _subscriptions: subscriptions,
        };
        this.refresh(cx);
        if let Some(open) = open {
            this.source_changed(open, cx);
        }
        this
    }

    /// Follows the source's file, theme and kind, and reads its records
    /// again [`DELAY`] after its buffer last changed, at once the first
    /// time.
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
            cx.notify();
        }
        if path != self.path {
            self.path = path;
            cx.notify();
        }
        if self.version == Some(version) {
            return;
        }
        let delay = match self.version {
            Some(_) => DELAY,
            None => Duration::ZERO,
        };
        self.version = Some(version);
        let separator = self.separator;
        self.read = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let read =
                cx.background_spawn(async move { Sheet::read(&text.to_string(), separator) });
            let sheet = Arc::new(read.await);
            this.update(cx, |this, cx| {
                if this.version == Some(version) {
                    this.shown = Some(version);
                    this.sheet = sheet;
                    this.refresh(cx);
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

    /// Works out the rows shown, filtered and sorted, from the sheet.
    fn refresh(&mut self, cx: &mut Context<Self>) {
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
            let numbers: Option<Vec<f64>> =
                (self.body()).all(|ix| number(cell(ix)).is_some()).then(|| {
                    (0..records.len())
                        .map(|ix| number(cell(ix)).flatten().unwrap_or(0.))
                        .collect()
                });
            rows.sort_by(|&a, &b| {
                let (x, y) = (cell(a), cell(b));
                let empty = x.trim().is_empty().cmp(&y.trim().is_empty());
                if empty != Ordering::Equal {
                    return empty;
                }
                let ordering = match &numbers {
                    Some(numbers) => numbers[a].total_cmp(&numbers[b]),
                    None => natural(x, y),
                };
                match order {
                    Order::Ascending => ordering,
                    Order::Descending => ordering.reverse(),
                }
            });
        }
        self.rows = rows;
        if let Some((record, _)) = self.cell
            && !self.rows.contains(&record)
        {
            self.cell = None;
        }
        cx.notify();
    }

    /// Sorts by `column` ascending, then descending, then not.
    fn cycle_sort(&mut self, column: usize, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            Some((sorted, Order::Ascending)) if sorted == column => {
                Some((column, Order::Descending))
            }
            Some((sorted, Order::Descending)) if sorted == column => None,
            _ => Some((column, Order::Ascending)),
        };
        self.refresh(cx);
    }

    fn set_header(&mut self, header: bool, cx: &mut Context<Self>) {
        self.header = header;
        self.refresh(cx);
    }

    /// Column `column`'s name: the header's cell, or its number.
    fn column_name(&self, column: usize) -> SharedString {
        let named = (self.header)
            .then(|| self.sheet.records.first()?.cells.get(column).cloned())
            .flatten()
            .filter(|name| !name.is_empty());
        named.unwrap_or_else(|| (column + 1).to_string().into())
    }

    /// The focused cell's position among the rows and its column.
    fn focused(&self) -> Option<(usize, usize)> {
        let (record, column) = self.cell?;
        let row = self.rows.iter().position(|&ix| ix == record)?;
        Some((row, column))
    }

    /// Focuses the cell at `row` among the rows, column `column`, scrolled
    /// into view.
    fn focus_cell(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        let Some(&record) = self.rows.get(row) else {
            return;
        };
        let column = column.min(self.sheet.columns.saturating_sub(1));
        self.cell = Some((record, column));
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        self.reveal_column(column);
        cx.notify();
    }

    /// Scrolls the grid sideways to show column `column`, as of the last
    /// frame's layout.
    fn reveal_column(&self, column: usize) {
        let state = self.scroll.0.borrow();
        let handle = &state.base_handle;
        let shown = handle.bounds().size.width;
        if shown <= Pixels::ZERO {
            return;
        }
        let advance = self.advance;
        let left = self.line_width(advance)
            + (0..column)
                .map(|k| self.column_width(k, advance))
                .sum::<Pixels>();
        let right = left + self.column_width(column, advance);
        let offset = handle.offset();
        let mut x = -offset.x;
        if right > x + shown {
            x = right - shown;
        }
        if left < x {
            x = left;
        }
        handle.set_offset(Point::new(-x, offset.y));
    }

    /// The line column's width.
    fn line_width(&self, advance: Pixels) -> Pixels {
        let last = self.sheet.records.last().map_or(1, |record| record.line);
        let digits = last.to_string().len().max(2);
        advance * (digits + 2) as f32
    }

    /// Column `column`'s width: its widest cell's, or its name's, room for
    /// the sort arrow, and a margin.
    fn column_width(&self, column: usize, advance: Pixels) -> Pixels {
        let cells = self.sheet.widths.get(column).copied().unwrap_or(0);
        let name = width(&self.column_name(column)).min(MAX_WIDTH);
        advance * (cells.max(name).max(1) + 4) as f32
    }

    /// The text of the cell at `record`, column `column`.
    fn cell_text(&self, record: usize, column: usize) -> SharedString {
        (self.sheet.records.get(record))
            .and_then(|record| record.cells.get(column).cloned())
            .unwrap_or_default()
    }

    /// Selects the field of `record`, column `column`, in the source
    /// editor, scrolled to and focused.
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
        let range = (self.sheet.records.get(record))
            .and_then(|record| record.fields.get(column).cloned())
            .or_else(|| {
                // A cell past a short record's last field: where it ends.
                let end = self.sheet.records.get(record)?.fields.last()?.end;
                Some(end..end)
            });
        let Some(range) = range else {
            return;
        };
        let workbench = self.workbench.clone();
        window.defer(cx, move |window, cx| {
            workbench
                .update(cx, |workbench, cx| {
                    workbench.reveal_csv_field(&source, range, window, cx)
                })
                .ok();
        });
    }

    /// The grid's keys: see the module's docs.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.secondary() && !m.alt && !m.shift && keystroke.key == "f" {
            window.focus(&self.filter.focus_handle(cx), cx);
            cx.stop_propagation();
            return;
        }
        if !self.focus.is_focused(window) {
            return;
        }
        if m.secondary() && !m.alt && !m.shift && keystroke.key == "c" {
            if let Some((record, column)) = self.cell {
                let text = self.cell_text(record, column);
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            }
            cx.stop_propagation();
            return;
        }
        let focused = self.focused();
        let last_column = self.sheet.columns.saturating_sub(1);
        let column = focused.map_or(0, |(_, column)| column);
        let row = focused.map_or(0, |(row, _)| row);
        if !m.modified() {
            match keystroke.key.as_str() {
                "home" => {
                    self.focus_cell(row, 0, cx);
                    cx.stop_propagation();
                    return;
                }
                "end" => {
                    self.focus_cell(row, last_column, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        let page = page_rows(&self.scroll, self.rows.len());
        match nav_key(event, focused.map(|(row, _)| row), self.rows.len(), page) {
            Some(NavKey::To(row)) => self.focus_cell(row, column, cx),
            Some(NavKey::Left) => self.focus_cell(row, column.saturating_sub(1), cx),
            Some(NavKey::Right) => self.focus_cell(row, (column + 1).min(last_column), cx),
            Some(NavKey::Confirm) => {
                if let Some((record, column)) = self.cell {
                    self.go_to_text(record, column, window, cx);
                }
            }
            None => return,
        }
        cx.stop_propagation();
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

    /// The pinned header: the line column's, then each column's name and
    /// sort arrow.
    fn header_row(
        &self,
        advance: Pixels,
        height: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let ui = fe_ui::ui_theme(cx);
        let offset = self.scroll.0.borrow().base_handle.offset().x;
        let mut row = div()
            .relative()
            .left(offset)
            .flex()
            .flex_none()
            .h(height)
            .items_center()
            .child(
                div()
                    .flex_none()
                    .w(self.line_width(advance))
                    .px_1()
                    .text_color(ui.muted_text)
                    .child(tr!("workbench-csv-table-line")),
            );
        for column in 0..self.sheet.columns {
            let name = self.column_name(column);
            let sorted = self
                .sort
                .filter(|(sorted, _)| *sorted == column)
                .map(|(_, order)| order);
            let (arrow, label) = match sorted {
                Some(Order::Ascending) => (
                    " ↑",
                    tr!("workbench-csv-table-sorted-ascending", name = name.clone()),
                ),
                Some(Order::Descending) => (
                    " ↓",
                    tr!("workbench-csv-table-sorted-descending", name = name.clone()),
                ),
                None => ("", tr!("workbench-csv-table-unsorted", name = name.clone())),
            };
            let (shown, _) = clipped(&name);
            let cell = div()
                .id(("csv-table-header", column))
                .debug_selector(move || format!("{}-{column}", verbatim!("csv-table-header")))
                .flex_none()
                .w(self.column_width(column, advance))
                .px_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(self.column_color(column))
                .hover(|style| style.bg(ui.row_hover))
                .cursor_pointer()
                .child(format!("{shown}{arrow}"))
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.cycle_sort(column, cx)),
                );
            row = row.child(fe_ui::node(cell, window, cx, Role::ColumnHeader, label));
        }
        div()
            .flex_none()
            .overflow_hidden()
            .border_b_1()
            .border_color(ui.border)
            .bg(ui.panel_background)
            .child(row)
    }

    /// Column `column`'s colour: its rainbow colour, or the text's.
    fn column_color(&self, column: usize) -> Hsla {
        (column < RAINBOW_COLUMNS)
            .then(|| Highlight::from_capture(RAINBOW[column % RAINBOW.len()]))
            .flatten()
            .and_then(|highlight| self.theme.syntax_color(highlight))
            .unwrap_or(self.theme.foreground)
    }

    /// Rows `range` of the grid.
    fn render_rows(
        &mut self,
        range: Range<usize>,
        advance: Pixels,
        height: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let focused_grid = self.focus.is_focused(window);
        let selected = match focused_grid {
            true => fe_ui::ui_theme(cx).row_selected,
            false => fe_ui::ui_theme(cx).row_selected_inactive,
        };
        let names: Vec<SharedString> = (0..self.sheet.columns)
            .map(|k| self.column_name(k))
            .collect();
        let size = self.rows.len();
        range
            .filter_map(|pos| {
                let ix = *self.rows.get(pos)?;
                let record = self.sheet.records.get(ix)?;
                let line = record.line;
                let mut row = div()
                    .id(("csv-table-row", ix))
                    .flex()
                    .h(height)
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .w(self.line_width(advance))
                            .px_1()
                            .text_color(self.theme.gutter_foreground)
                            .child(line.to_string()),
                    );
                for (column, name) in names.iter().enumerate() {
                    let value = record.cells.get(column).cloned().unwrap_or_default();
                    let (shown, clipped) = clipped(&value);
                    let label = tr!(
                        "workbench-csv-table-cell",
                        header = name.clone(),
                        text = value.clone(),
                        line = line
                    );
                    let cell = div()
                        .id(("csv-table-cell", column))
                        .debug_selector(move || {
                            format!("{}-{pos}-{column}", verbatim!("csv-table-cell"))
                        })
                        .flex_none()
                        .w(self.column_width(column, advance))
                        .h_full()
                        .px_1()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(self.column_color(column))
                        .when(self.cell == Some((ix, column)), |cell| cell.bg(selected))
                        .when(clipped, |cell| {
                            cell.tooltip(fe_ui::tooltip_text(value.clone()))
                        })
                        .child(shown)
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.cell = Some((ix, column));
                            window.focus(&this.focus, cx);
                            if event.click_count() == 2 {
                                this.go_to_text(ix, column, window, cx);
                            }
                            cx.notify();
                        }));
                    row = row.child(fe_ui::node_with(
                        cell,
                        window,
                        cx,
                        Role::Cell,
                        label,
                        States {
                            selected: Some(self.cell == Some((ix, column))),
                            ..States::default()
                        },
                    ));
                }
                let row = fe_ui::node_with(
                    row,
                    window,
                    cx,
                    Role::Row,
                    tr!("workbench-csv-table-row", line = line),
                    States {
                        position_in_set: Some(pos + 1),
                        size_of_set: Some(size),
                        ..States::default()
                    },
                );
                Some(row.into_any_element())
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn source(&self) -> &WeakEntity<EditorView> {
        &self.source
    }

    #[cfg(test)]
    pub(crate) fn filter(&self) -> &Entity<TextField> {
        &self.filter
    }

    /// The columns' names, as the header shows them.
    #[cfg(test)]
    pub(crate) fn column_names(&self) -> Vec<String> {
        (0..self.sheet.columns)
            .map(|k| self.column_name(k).to_string())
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
        self.shown
    }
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

/// How wide `text` shows on one line, in display columns.
fn width(text: &str) -> usize {
    flat(text).map(|ch| ch.width().unwrap_or(0)).sum()
}

/// `text`'s chars with each line break shown as a space.
fn flat(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|&ch| ch != '\r')
        .map(|ch| if ch == '\n' { ' ' } else { ch })
}

/// `text` on one line, cut to [`MAX_WIDTH`] display columns with an
/// ellipsis if it's wider; and whether it was.
fn clipped(text: &str) -> (SharedString, bool) {
    if width(text) <= MAX_WIDTH {
        return (flat(text).collect::<String>().into(), false);
    }
    let mut shown = String::new();
    let mut taken = 0;
    for ch in flat(text) {
        let wide = ch.width().unwrap_or(0);
        if taken + wide > MAX_WIDTH - 1 {
            break;
        }
        shown.push(ch);
        taken += wide;
    }
    shown.push('…');
    (shown.into(), true)
}

/// `cell`'s value as a number: `Some(None)` for an empty cell, `None` for
/// one that isn't a number.
fn number(cell: &str) -> Option<Option<f64>> {
    let cell = cell.trim();
    if cell.is_empty() {
        return Some(None);
    }
    let value: f64 = cell.parse().ok()?;
    value.is_finite().then_some(Some(value))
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
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CsvTableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let font = self.theme.font();
        let font_size = self.theme.font_size;
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font);
        let advance = (text_system.advance(font_id, font_size, 'm'))
            .map(|advance| advance.width)
            .or_else(|_| text_system.em_advance(font_id, font_size))
            .unwrap_or(font_size * 0.6);
        self.advance = advance;
        let height = (font_size * self.theme.line_height).round() + px(4.);
        let toolbar = self.toolbar(cx);
        let header = self.header_row(advance, height, window, cx);
        let list = uniform_list(
            "csv-table-rows",
            self.rows.len(),
            cx.processor(move |this, range, window, cx| {
                this.render_rows(range, advance, height, window, cx)
            }),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll)
        .flex_1();
        let title = self.tab_title(cx);
        let grid = div()
            .id("csv-table-grid")
            .debug_selector(|| "csv-table-grid".into())
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(self.theme.background)
            .font(font)
            .text_size(font_size)
            .child(header)
            .child(list);
        let grid = fe_ui::node(grid, window, cx, Role::Table, title);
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
            .child(grid)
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

    fn new_csv_table(
        &self,
        source: &Entity<EditorView>,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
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
        let workbench = cx.entity();
        cx.new(|cx| CsvTableView::new(start, &workbench, window, cx))
    }

    /// Selects `range` in `source`, in the pane showing it, scrolled to and
    /// focused.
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
        pane.update(cx, |pane, cx| pane.activate(ix, window, cx));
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
    use super::*;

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
}
