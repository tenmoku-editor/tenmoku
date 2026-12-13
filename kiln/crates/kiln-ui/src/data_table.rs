// SPDX-License-Identifier: Apache-2.0

//! [`DataTable`]: a [`TableModel`]'s rows and columns as a grid, over
//! GPUI's `uniform_list`, so only the rows in view are drawn.
//!
//! - **Columns.** Each is as wide as its widest cell, or its header, up to
//!   [`MAX_WIDTH`] display columns; a wider cell ends in an ellipsis, with
//!   its full text as its tooltip. The widths come from the first
//!   [`MEASURED_ROWS`] rows and from rows as they come into view, so a
//!   large model isn't read through up front; they only grow until
//!   [`DataTable::set_model`] starts them over. A model with
//!   [`TableModel::row_labels_heading`] has a leading gutter of row labels.
//! - **Header.** Pinned over the rows while they scroll, unless
//!   [`DataTable::set_header_pinned`] makes it the first row. Each column's
//!   header is a [`Button`] (so it's in the tab order) that reports
//!   [`DataTableEvent::HeaderClicked`]; the sort itself is the host's, which
//!   shows it with [`DataTable::set_sort`]'s arrow.
//! - **Keys**, on the focused table: the arrows move the focused cell,
//!   Home and End to its row's ends, Page Up and Down a page, Enter
//!   activates it ([`DataTableEvent::CellActivated`], as a double click
//!   does) and secondary-c copies its text ([`crate::clipboard::write_text`]).
//! - **Paging.** [`DataTableEvent::NearEnd`] is sent once a row within
//!   [`NEAR_END`] of the last is drawn, and again after the row count grows.
//! - **Assistive technology.** A `Table` named by
//!   [`TableModel::accessible_name`], of `Row`s of `Cell`s, each cell named
//!   `<header>: <text>, row <label>`; a column header's name says how it
//!   sorts.
//!
//! The ids a test finds things by start with the id given to
//! [`DataTable::new`]: `<id>-header-<column>`, `<id>-cell-<row>-<column>`.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Context, ElementId, EventEmitter, FocusHandle,
    Focusable, Font, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ListHorizontalSizingBehavior, MouseButton, ParentElement as _, Pixels, Point, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListDecoration, UniformListScrollHandle, Window, div, font, prelude::FluentBuilder as _,
    px, uniform_list,
};
use kiln_l10n::{Text, tr, verbatim};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::{
    ActiveTheme as _, Button, CODE, FamilySlot, FontFamilies, Role, RowState, States,
    clipboard::{self, Origin, OriginKind},
    nav::{NavKey, nav_key, page_rows},
    node, node_with,
    scroll_area::scrollbar,
    tooltip_text,
};

/// The widest a column gets, in display columns.
pub(crate) const MAX_WIDTH: usize = 40;

/// How many rows, from the first, the column widths are measured over
/// before they're drawn.
pub(crate) const MEASURED_ROWS: usize = 2_000;

/// How close to the last row a drawn row sends [`DataTableEvent::NearEnd`].
pub(crate) const NEAR_END: usize = 100;

/// What a [`DataTable`] shows: its columns' headers and its rows' cells,
/// by position.
pub trait TableModel: 'static {
    fn column_count(&self) -> usize;

    /// Column `column`'s name, shown in its header.
    fn header(&self, column: usize) -> SharedString;

    fn row_count(&self) -> usize;

    fn cell(&self, row: usize, column: usize) -> TableCell;

    /// Column `column`'s text colour, such as CSV's rainbow column colour:
    /// the table's text colour if `None`.
    fn column_color(&self, _column: usize, _cx: &App) -> Option<Hsla> {
        None
    }

    /// Row `row`'s label in the leading gutter: a CSV line number, a result
    /// row number. Shown only with a [`TableModel::row_labels_heading`].
    fn row_label(&self, _row: usize) -> Option<SharedString> {
        None
    }

    /// The gutter's heading, which also gives the table a gutter: none by
    /// default. A screen reader hears a row by its label, or its number
    /// from 1 without one.
    fn row_labels_heading(&self) -> Option<SharedString> {
        None
    }

    /// How many display columns `text`, on one line, takes: by default one
    /// for each grapheme. A model whose text has wide characters says so.
    fn text_width(&self, text: &str) -> usize {
        text.graphemes(true).count()
    }

    /// The table's name to a screen reader. Unnamed by default.
    fn accessible_name(&self, _cx: &App) -> SharedString {
        SharedString::default()
    }
}

/// One cell's text and how it's drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableCell {
    pub text: SharedString,
    pub style: CellStyle,
}

impl TableCell {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            style: CellStyle::Normal,
        }
    }
}

/// How a cell's text is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellStyle {
    #[default]
    Normal,
    /// In the muted colour: a NULL.
    Muted,
    /// Right-aligned: a number.
    Number,
}

/// Which way a sorted column's arrow points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortState {
    Ascending,
    Descending,
}

/// What a [`DataTable`] tells its subscribers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataTableEvent {
    /// Column `0`'s header was clicked, or pressed from the keyboard.
    HeaderClicked(usize),
    /// A cell was double-clicked, or Enter was pressed on the focused one.
    CellActivated { row: usize, column: usize },
    /// A click or a key moved the focused cell.
    FocusMoved { row: usize, column: usize },
    /// A row near the last was drawn: time to load more.
    NearEnd,
}

/// A table's font, row height and colours; its header's are the theme's.
#[derive(Clone, Debug, PartialEq)]
pub struct TableLook {
    pub font: Font,
    pub font_size: Pixels,
    pub row_height: Pixels,
    pub background: Hsla,
    /// A cell's text, in a column without a [`TableModel::column_color`].
    pub text: Hsla,
    /// The row labels and [`CellStyle::Muted`] cells.
    pub muted: Hsla,
}

impl TableLook {
    /// The theme's code font and colours.
    pub fn from_theme(cx: &App) -> Self {
        let family = (cx.try_global::<FontFamilies>().cloned())
            .unwrap_or_default()
            .family(FamilySlot::Code, cx);
        let c = &cx.theme().colors;
        Self {
            font: font(family),
            font_size: CODE.size,
            row_height: CODE.line_height + px(4.),
            background: c.surface.background,
            text: c.text.primary,
            muted: c.text.muted,
        }
    }
}

/// A grid of a model's cells; see the module's docs. Subscribe with
/// `cx.subscribe_in(&table, window, ..)` for its [`DataTableEvent`]s.
pub struct DataTable<M: TableModel> {
    /// What its parts' ids start with.
    id: SharedString,
    model: M,
    look: TableLook,
    sort: Option<(usize, SortState)>,
    header_pinned: bool,
    /// The focused cell: its row and column.
    focused: Option<(usize, usize)>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The scrollbar's thumb while it's dragged.
    grab: Rc<Cell<Option<Pixels>>>,
    /// Each column's widest measured cell, in display columns, at most
    /// [`MAX_WIDTH`].
    widths: Vec<usize>,
    /// The widest measured row label.
    label_width: usize,
    /// The rows from the first measured before they're drawn.
    measured: usize,
    /// The row count as of the last change to the model.
    rows: usize,
    /// Whether [`DataTableEvent::NearEnd`] was sent for these rows.
    near_end_sent: bool,
    /// The font's advance, as of the last frame.
    advance: Pixels,
}

impl<M: TableModel> EventEmitter<DataTableEvent> for DataTable<M> {}

impl<M: TableModel> DataTable<M> {
    /// A table of `model`, its parts' ids starting with `id`.
    pub fn new(id: impl Into<SharedString>, model: M, cx: &mut Context<Self>) -> Self {
        let mut table = Self {
            id: id.into(),
            model,
            look: TableLook::from_theme(cx),
            sort: None,
            header_pinned: true,
            focused: None,
            // A tab stop, before the headers' buttons.
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            grab: Rc::default(),
            widths: Vec::new(),
            label_width: 0,
            measured: 0,
            rows: 0,
            near_end_sent: false,
            advance: px(8.),
        };
        table.set_model_quietly();
        table
    }

    pub fn model(&self) -> &M {
        &self.model
    }

    /// The model, to change its rows; call [`DataTable::model_changed`]
    /// after.
    pub fn model_mut(&mut self) -> &mut M {
        &mut self.model
    }

    /// For the model's owner once its rows change: keeps the widths
    /// measured (measuring rows new among the first [`MEASURED_ROWS`]),
    /// keeps the focused cell where it is if it's still there, and sends
    /// [`DataTableEvent::NearEnd`] again if the rows grew.
    pub fn model_changed(&mut self, cx: &mut Context<Self>) {
        let count = self.model.row_count();
        if count > self.rows {
            self.near_end_sent = false;
        }
        self.rows = count;
        self.measured = self.measured.min(count);
        self.measure_first_rows();
        self.clamp_focus();
        cx.notify();
    }

    /// Shows `model` in place of the last, its widths measured afresh.
    pub fn set_model(&mut self, model: M, cx: &mut Context<Self>) {
        self.model = model;
        self.set_model_quietly();
        cx.notify();
    }

    fn set_model_quietly(&mut self) {
        self.widths.clear();
        self.label_width = 0;
        self.measured = 0;
        self.rows = self.model.row_count();
        self.near_end_sent = false;
        self.measure_first_rows();
        if let Some(last) = self.rows.checked_sub(1) {
            // Labels mostly count up: the gutter's width from the start.
            self.measure_label(last);
        }
        self.clamp_focus();
    }

    pub fn look(&self) -> &TableLook {
        &self.look
    }

    pub fn set_look(&mut self, look: TableLook, cx: &mut Context<Self>) {
        if self.look != look {
            self.look = look;
            cx.notify();
        }
    }

    /// Draws column `.0`'s header with an arrow pointing `.1`'s way, or no
    /// arrow. The rows are the model's to sort.
    pub fn set_sort(&mut self, sort: Option<(usize, SortState)>, cx: &mut Context<Self>) {
        self.sort = sort;
        cx.notify();
    }

    pub fn sort(&self) -> Option<(usize, SortState)> {
        self.sort
    }

    /// Whether the header stays over the rows as they scroll (the default)
    /// or scrolls away as their first.
    pub fn set_header_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        self.header_pinned = pinned;
        cx.notify();
    }

    /// The focused cell: its row and column.
    pub fn focused_cell(&self) -> Option<(usize, usize)> {
        self.focused
    }

    /// Focuses the cell at `.0`, column `.1` (`None` for none), without
    /// scrolling or an event: for the table's owner, keeping the focus on a
    /// row its sort moved. [`DataTable::scroll_to`] shows it.
    pub fn set_focused_cell(&mut self, cell: Option<(usize, usize)>, cx: &mut Context<Self>) {
        self.focused = cell;
        self.clamp_focus();
        cx.notify();
    }

    /// Scrolls row `row` into view.
    pub fn scroll_to(&self, row: usize) {
        let first = usize::from(!self.header_pinned);
        self.scroll
            .scroll_to_item(row + first, ScrollStrategy::Nearest);
    }

    /// A focused cell that's gone goes, and one past the last column moves
    /// to it.
    fn clamp_focus(&mut self) {
        let (rows, columns) = (self.model.row_count(), self.model.column_count());
        self.focused = (self.focused)
            .filter(|&(row, _)| row < rows && columns > 0)
            .map(|(row, column)| (row, column.min(columns - 1)));
    }

    /// Measures rows from [`DataTable::measured`] up to the first
    /// [`MEASURED_ROWS`].
    fn measure_first_rows(&mut self) {
        let end = self.model.row_count().min(MEASURED_ROWS);
        for row in self.measured..end {
            self.measure_row(row);
        }
        self.measured = self.measured.max(end);
    }

    /// Widens the columns to row `row`'s cells: whether any widened.
    fn measure_row(&mut self, row: usize) -> bool {
        let columns = self.model.column_count();
        if self.widths.len() < columns {
            self.widths.resize(columns, 0);
        }
        let mut widened = self.measure_label(row);
        for column in 0..columns {
            let text = self.model.cell(row, column).text;
            let width = self.model.text_width(&flat(&text)).min(MAX_WIDTH);
            if width > self.widths[column] {
                self.widths[column] = width;
                widened = true;
            }
        }
        widened
    }

    fn measure_label(&mut self, row: usize) -> bool {
        let width =
            (self.model.row_label(row)).map_or(0, |label| self.model.text_width(&flat(&label)));
        let widened = width > self.label_width;
        self.label_width = self.label_width.max(width);
        widened
    }

    /// The gutter's width, if the table has one.
    fn gutter_width(&self) -> Option<Pixels> {
        self.model.row_labels_heading()?;
        Some(self.advance * (self.label_width.max(2) + 2) as f32)
    }

    /// Column `column`'s width: its widest cell's or its header's, room for
    /// the sort arrow, and a margin.
    fn column_width(&self, column: usize) -> Pixels {
        let cells = self.widths.get(column).copied().unwrap_or(0);
        let header = (self.model.text_width(&flat(&self.model.header(column)))).min(MAX_WIDTH);
        self.advance * (cells.max(header).max(1) + 4) as f32
    }

    /// Focuses the cell at `row`, column `column`, scrolled into view, as a
    /// key or a click does.
    fn focus_cell(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        let columns = self.model.column_count();
        if row >= self.model.row_count() || columns == 0 {
            return;
        }
        let cell = (row, column.min(columns - 1));
        self.scroll_to(row);
        self.reveal_column(cell.1);
        cx.notify();
        if self.focused != Some(cell) {
            self.focused = Some(cell);
            cx.emit(DataTableEvent::FocusMoved {
                row: cell.0,
                column: cell.1,
            });
        }
    }

    /// Scrolls sideways to show column `column`, as of the last frame's
    /// layout.
    fn reveal_column(&self, column: usize) {
        let state = self.scroll.0.borrow();
        let handle = &state.base_handle;
        let shown = handle.bounds().size.width;
        if shown <= Pixels::ZERO {
            return;
        }
        let left = self.gutter_width().unwrap_or_default()
            + (0..column).map(|k| self.column_width(k)).sum::<Pixels>();
        let right = left + self.column_width(column);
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

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A header's button, focused within the table, takes its own keys.
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.secondary() && !m.alt && !m.shift && keystroke.key == "c" {
            if let Some((row, column)) = self.focused {
                let text = self.model.cell(row, column).text.to_string();
                clipboard::write_text(cx, text, Origin::new(OriginKind::Copy));
            }
            cx.stop_propagation();
            return;
        }
        let count = self.model.row_count();
        let last_column = self.model.column_count().saturating_sub(1);
        let (row, column) = self.focused.unwrap_or((0, 0));
        if !m.modified() {
            let to = match keystroke.key.as_str() {
                "home" => Some(0),
                "end" => Some(last_column),
                _ => None,
            };
            if let Some(to) = to {
                self.focus_cell(row, to, cx);
                cx.stop_propagation();
                return;
            }
        }
        let first = usize::from(!self.header_pinned);
        let page = page_rows(&self.scroll, count + first);
        match nav_key(event, self.focused.map(|(row, _)| row), count, page) {
            Some(NavKey::To(row)) => self.focus_cell(row, column, cx),
            Some(NavKey::Left) => self.focus_cell(row, column.saturating_sub(1), cx),
            Some(NavKey::Right) => self.focus_cell(row, (column + 1).min(last_column), cx),
            Some(NavKey::Confirm) => {
                if let Some((row, column)) = self.focused {
                    cx.emit(DataTableEvent::CellActivated { row, column });
                }
            }
            None => return,
        }
        cx.stop_propagation();
    }

    fn on_cell_click(
        &mut self,
        row: usize,
        column: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.focus_cell(row, column, cx);
        if event.click_count() == 2 {
            cx.emit(DataTableEvent::CellActivated { row, column });
        }
    }

    /// The header row: the gutter's heading, then each column's header and
    /// sort arrow.
    fn header_row(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        let height = self.look.row_height;
        let mut row = div()
            .flex()
            .flex_none()
            .h(height)
            .items_center()
            .border_b_1()
            .border_color(c.border.default)
            .bg(c.surface.panel)
            .children(
                (self.gutter_width().zip(self.model.row_labels_heading())).map(
                    |(width, heading)| {
                        div()
                            .flex_none()
                            .w(width)
                            .px_1()
                            .text_color(c.text.muted)
                            .child(heading)
                    },
                ),
            );
        for column in 0..self.model.column_count() {
            let name = self.model.header(column);
            let sorted = (self.sort)
                .filter(|(sorted, _)| *sorted == column)
                .map(|(_, order)| order);
            let (arrow, label) = match sorted {
                Some(SortState::Ascending) => (
                    verbatim!(" ↑"),
                    tr!("kiln-ui-data-table-sorted-ascending", name = name.clone()),
                ),
                Some(SortState::Descending) => (
                    verbatim!(" ↓"),
                    tr!("kiln-ui-data-table-sorted-descending", name = name.clone()),
                ),
                None => ("", tr!("kiln-ui-data-table-unsorted", name = name.clone())),
            };
            let (shown, clipped) = self.clipped(&name);
            let id = self.id.clone();
            let button = Button::new(
                (
                    SharedString::from(format!("{id}-{}", verbatim!("header"))),
                    column,
                ),
                Text::verbatim(format!("{shown}{arrow}")),
            )
            .ghost()
            .name(label.clone())
            .debug_selector(move || format!("{id}-{}-{column}", verbatim!("header")))
            .w(self.column_width(column))
            .h(height)
            .px_1()
            .justify_start()
            .rounded_none()
            .border_0()
            .text_size(self.look.font_size)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.color(column, cx))
            .when(clipped, |button| {
                button.tooltip(full_text_tooltip(name.clone()))
            })
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                cx.emit(DataTableEvent::HeaderClicked(column))
            }));
            let header = div()
                .id(("data-table-column-header", column))
                .flex_none()
                .child(button);
            row = row.child(node(header, window, cx, Role::ColumnHeader, label));
        }
        row.into_any_element()
    }

    /// Column `column`'s text colour.
    fn color(&self, column: usize, cx: &App) -> Hsla {
        self.model
            .column_color(column, cx)
            .unwrap_or(self.look.text)
    }

    /// `text` on one line, clipped ([`clipped`]) by the model's widths.
    fn clipped(&self, text: &str) -> (SharedString, bool) {
        clipped(text, |text| self.model.text_width(text))
    }

    /// Items `range` of the list: rows, after the header if it isn't
    /// pinned.
    fn render_items(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let first = usize::from(!self.header_pinned);
        let rows = range.start.saturating_sub(first)..range.end.saturating_sub(first);
        let mut widened = false;
        for row in rows.clone() {
            widened |= self.measure_row(row);
        }
        if widened {
            // Rows drawn before were narrower: draw again at the new widths.
            cx.notify();
        }
        let count = self.model.row_count();
        if !self.near_end_sent && rows.end > 0 && rows.end + NEAR_END >= count {
            self.near_end_sent = true;
            cx.emit(DataTableEvent::NearEnd);
        }
        let header = (range.start < first).then(|| self.header_row(window, cx));
        header
            .into_iter()
            .chain(rows.map(|row| self.render_row(row, count, window, cx)))
            .collect()
    }

    /// Row `row` of `count`.
    fn render_row(
        &mut self,
        row: usize,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self.focus.is_focused(window);
        let selected = RowState {
            selected: true,
            focused,
            hovered: false,
        }
        .colors(&cx.theme().colors)
        .0;
        let label = self.model.row_label(row);
        let said = label
            .clone()
            .unwrap_or_else(|| (row + 1).to_string().into());
        let mut element = div()
            .id(("data-table-row", row))
            .flex()
            .h(self.look.row_height)
            .items_center()
            .children(self.gutter_width().map(|width| {
                div()
                    .flex_none()
                    .w(width)
                    .px_1()
                    .text_color(self.look.muted)
                    .children(label.map(|label| flat(&label)))
            }));
        let columns = self.model.column_count();
        for column in 0..columns {
            let cell = self.model.cell(row, column);
            let (shown, clipped) = self.clipped(&cell.text);
            let name = tr!(
                "kiln-ui-data-table-cell",
                header = self.model.header(column),
                text = cell.text.clone(),
                row = said.clone()
            );
            let is_focused = self.focused == Some((row, column));
            let id = self.id.clone();
            let element_cell = div()
                // Unique in the table, so each is its own a11y node.
                .id(("data-table-cell", row * columns + column))
                .debug_selector(move || format!("{id}-{}-{row}-{column}", verbatim!("cell")))
                .flex_none()
                .w(self.column_width(column))
                .h_full()
                .px_1()
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(match cell.style {
                    CellStyle::Muted => self.look.muted,
                    CellStyle::Normal | CellStyle::Number => self.color(column, cx),
                })
                .when(cell.style == CellStyle::Number, |cell| cell.justify_end())
                .when_some(selected.filter(|_| is_focused), |cell, selected| {
                    cell.bg(selected)
                })
                .when(clipped, |element| {
                    element.tooltip(full_text_tooltip(cell.text.clone()))
                })
                .child(shown)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.on_cell_click(row, column, event, window, cx)
                }));
            let states = States {
                selected: Some(is_focused),
                ..States::default()
            };
            element = element.child(node_with(
                element_cell,
                window,
                cx,
                Role::Cell,
                name,
                states,
            ));
        }
        let states = States {
            position_in_set: Some(row + 1),
            size_of_set: Some(count),
            ..States::default()
        };
        let name = tr!("kiln-ui-data-table-row", row = said);
        node_with(element, window, cx, Role::Row, name, states).into_any_element()
    }

    /// The font's advance, `m`'s width.
    fn measure_advance(&self, window: &Window) -> Pixels {
        let size = self.look.font_size;
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&self.look.font);
        (text_system.advance(font_id, size, 'm'))
            .map(|advance| advance.width)
            .or_else(|_| text_system.em_advance(font_id, size))
            .unwrap_or(size * 0.6)
    }
}

/// `text` on one line, cut to [`MAX_WIDTH`] display columns (as `width`
/// measures them), between graphemes, with an ellipsis if it's wider; and
/// whether it was.
pub(crate) fn clipped(text: &str, width: impl Fn(&str) -> usize) -> (SharedString, bool) {
    let flat = flat(text);
    if width(&flat) <= MAX_WIDTH {
        return (flat.into(), false);
    }
    let mut shown = String::new();
    let mut taken = 0;
    for grapheme in flat.graphemes(true) {
        let wide = width(grapheme);
        if taken + wide > MAX_WIDTH - 1 {
            break;
        }
        shown.push_str(grapheme);
        taken += wide;
    }
    shown.push('…');
    (shown.into(), true)
}

/// A clipped header's or cell's tooltip: its whole `text`.
fn full_text_tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let build = tooltip_text(text.clone());
    move |window, cx| {
        #[cfg(test)]
        SHOWN_TOOLTIP.with(|shown| shown.replace(Some(text.to_string())));
        build(window, cx)
    }
}

#[cfg(test)]
thread_local! {
    static SHOWN_TOOLTIP: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The text of the last clipped header's or cell's tooltip shown.
#[cfg(test)]
pub(crate) fn shown_tooltip() -> Option<String> {
    SHOWN_TOOLTIP.with(|shown| shown.borrow().clone())
}

/// `text` with each line break shown as a space.
fn flat(text: &str) -> String {
    text.chars()
        .filter(|&ch| ch != '\r')
        .map(|ch| if ch == '\n' { ' ' } else { ch })
        .collect()
}

/// The pinned header, laid out where the list's rows are, so it takes the
/// same horizontal scroll as theirs once the list has clamped it, and
/// moved back up over the list's top padding.
struct PinnedHeader {
    header: RefCell<Option<AnyElement>>,
    height: Pixels,
}

impl UniformListDecoration for PinnedHeader {
    fn compute(
        &self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        _: Pixels,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        // `bounds` is the rows' origin moved by the scroll: the header goes
        // at the list's top, across as far as the rows show.
        div()
            .child(
                div()
                    .id("data-table-pinned-header")
                    .relative()
                    .top(-scroll_offset.y - self.height)
                    .min_w(bounds.size.width - scroll_offset.x)
                    .occlude()
                    .children(self.header.borrow_mut().take()),
            )
            .into_any_element()
    }
}

impl<M: TableModel> Focusable for DataTable<M> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<M: TableModel> Render for DataTable<M> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance = self.measure_advance(window);
        let pinned = self.header_pinned;
        let count = self.model.row_count();
        let items = count + usize::from(!pinned);
        let list = uniform_list(
            ElementId::from((self.id.clone(), 0)),
            items,
            cx.processor(|this, range, window, cx| this.render_items(range, window, cx)),
        )
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll)
        .flex_1();
        // Pinned over rows, the header is drawn in the list, as a
        // decoration over its top padding; with no rows, above it.
        let (list, above) = match (pinned, count) {
            (true, 0) => (list, Some(self.header_row(window, cx))),
            (true, _) => {
                let header = PinnedHeader {
                    header: RefCell::new(Some(self.header_row(window, cx))),
                    height: self.look.row_height,
                };
                (list.pt(self.look.row_height).with_decoration(header), None)
            }
            (false, _) => (list, None),
        };
        let focus = self.focus.clone();
        let handle = self.scroll.0.borrow().base_handle.clone();
        let table = div()
            .id(ElementId::from((self.id.clone(), 1)))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&focus, cx)
            })
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.look.background)
            .font(self.look.font.clone())
            .text_size(self.look.font_size)
            .children(above)
            .child(list)
            .child(scrollbar(handle, self.grab.clone(), cx));
        let name = self.model.accessible_name(cx);
        node(table, window, cx, Role::Table, name)
    }
}
