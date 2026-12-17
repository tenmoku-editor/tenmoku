// SPDX-License-Identifier: Apache-2.0

//! DataTable: a stand-in model's 3 columns and 10,000 rows, drawn a screen
//! at a time, moved through by key, sorted by its host, paged, its focused
//! cell put on the clipboard, and named for a screen reader. The stand-in
//! and its host serve the editing tests (`data_table_editing.rs`) too.

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, KeyUpEvent, Keystroke,
    Modifiers, ParentElement as _, Pixels, Render, ScrollDelta, ScrollWheelEvent, SharedString,
    Styled as _, Subscription, TestAppContext, VisualTestContext, Window, div, point, px,
};

use super::{draw, press};
use crate::{
    DataTable, DataTableEvent, Role, SortState, TableCell, TableModel,
    clipboard::{ClipboardLog, Limits, OriginKind, history},
    data_table::{MAX_WIDTH, NEAR_END, clipped, shown_tooltip},
    nodes,
};

/// `r<row>c<column>` in each cell, under `id`, `name` and `score`; rows
/// labelled from 1.
pub(super) struct Numbers {
    pub(super) rows: usize,
    pub(super) columns: usize,
    /// Column 1's header, in place of `name`.
    long_header: bool,
    /// Cells of `wide` chars in place of `r<row>c<column>`, in rows from
    /// `wide_from`.
    pub(super) wide: Option<usize>,
    wide_from: usize,
    /// The column whose cells can be edited.
    pub(super) editable: Option<usize>,
}

impl Numbers {
    pub(super) fn new(rows: usize) -> Self {
        Self {
            rows,
            columns: 3,
            long_header: false,
            wide: None,
            wide_from: 0,
            editable: None,
        }
    }
}

impl TableModel for Numbers {
    fn column_count(&self) -> usize {
        self.columns
    }

    fn header(&self, column: usize) -> SharedString {
        match column {
            1 if self.long_header => "a header far longer than forty display columns".into(),
            _ => ["id", "name", "score"][column].into(),
        }
    }

    fn row_count(&self) -> usize {
        self.rows
    }

    fn cell(&self, row: usize, column: usize) -> TableCell {
        match self.wide.filter(|_| row >= self.wide_from) {
            Some(chars) => TableCell::new("w".repeat(chars)),
            None => TableCell::new(format!("r{row}c{column}")),
        }
    }

    fn row_label(&self, row: usize) -> Option<SharedString> {
        Some((row + 1).to_string().into())
    }

    fn row_labels_heading(&self) -> Option<SharedString> {
        Some("#".into())
    }

    fn accessible_name(&self, _: &gpui::App) -> SharedString {
        "Numbers".into()
    }

    fn editable(&self, _: usize, column: usize) -> bool {
        self.editable == Some(column)
    }
}

pub(super) struct Host {
    table: Entity<DataTable<Numbers>>,
    width: Pixels,
    events: Vec<DataTableEvent>,
    _events: Subscription,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(div().w(self.width).h(px(240.)).child(self.table.clone()))
    }
}

pub(super) fn host_of(
    model: Numbers,
    width: Pixels,
    cx: &mut TestAppContext,
) -> (Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = cx.add_window_view(|window, cx| {
        let table = cx.new(|cx| DataTable::new("t", model, cx));
        let events = cx.subscribe_in(&table, window, |host: &mut Host, _, event, _, _| {
            host.events.push(event.clone())
        });
        Host {
            table,
            width,
            events: Vec::new(),
            _events: events,
        }
    });
    draw(cx);
    (host, cx)
}

fn host(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    host_of(Numbers::new(10_000), px(600.), cx)
}

pub(super) fn table(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<DataTable<Numbers>> {
    host.read_with(cx, |host, _| host.table.clone())
}

pub(super) fn take_events(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<DataTableEvent> {
    host.update(cx, |host, _| std::mem::take(&mut host.events))
}

pub(super) fn focus(host: &Entity<Host>, cx: &mut VisualTestContext) {
    let table = table(host, cx);
    cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
    draw(cx);
}

pub(super) fn focused(host: &Entity<Host>, cx: &mut VisualTestContext) -> Option<(usize, usize)> {
    table(host, cx).read_with(cx, |table, _| table.focused_cell())
}

pub(super) fn drawn(selector: &str, cx: &mut VisualTestContext) -> bool {
    let selector: &'static str = selector.to_owned().leak();
    cx.debug_bounds(selector).is_some()
}

pub(super) fn left(selector: &str, cx: &mut VisualTestContext) -> Pixels {
    let selector: &'static str = selector.to_owned().leak();
    cx.debug_bounds(selector).expect(selector).left()
}

/// The a11y nodes of `role` drawn last, by label.
pub(super) fn named(role: Role, cx: &mut VisualTestContext) -> Vec<crate::Node> {
    cx.update(|window, cx| {
        (nodes(window, cx).into_iter())
            .filter(|node| node.role == role)
            .collect()
    })
}

#[gpui::test]
fn data_table_draws_only_visible_rows(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    assert!(drawn("t-cell-0-0", cx));
    assert!(drawn("t-cell-3-2", cx));
    assert!(!drawn("t-cell-40-0", cx), "a row far below isn't drawn");
    cx.update(|_, cx| crate::clear_nodes(cx));
    cx.update(|window, _| window.refresh());
    draw(cx);
    let rows = named(Role::Row, cx).len();
    assert!((5..20).contains(&rows), "{rows} rows drawn of 10,000");

    table(&host, cx).update(cx, |table, _| table.scroll_to(9_999));
    draw(cx);
    assert!(drawn("t-cell-9999-0", cx));
    assert!(!drawn("t-cell-0-0", cx));
    // The header stays pinned over the rows.
    assert!(drawn("t-header-0", cx));
}

#[gpui::test]
fn data_table_keys_move_the_focused_cell(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    focus(&host, cx);
    assert_eq!(focused(&host, cx), None);

    press("down", cx);
    assert_eq!(focused(&host, cx), Some((0, 0)));
    press("right right right", cx);
    assert_eq!(focused(&host, cx), Some((0, 2)), "stops at the last column");
    press("left", cx);
    assert_eq!(focused(&host, cx), Some((0, 1)));
    press("home", cx);
    assert_eq!(focused(&host, cx), Some((0, 0)));
    press("end", cx);
    assert_eq!(focused(&host, cx), Some((0, 2)));
    press("down down", cx);
    assert_eq!(focused(&host, cx), Some((2, 2)));
    press("up", cx);
    assert_eq!(focused(&host, cx), Some((1, 2)));

    press("pagedown", cx);
    let (row, column) = focused(&host, cx).unwrap();
    assert!((5..20).contains(&(row - 1)), "a page down: {row}");
    assert_eq!(column, 2);
    assert!(drawn(&format!("t-cell-{row}-2"), cx), "scrolled into view");

    let events = take_events(&host, cx);
    assert_eq!(events[0], DataTableEvent::FocusMoved { row: 0, column: 0 });
    assert_eq!(
        events.last(),
        Some(&DataTableEvent::FocusMoved { row, column: 2 })
    );

    press("enter", cx);
    assert_eq!(
        take_events(&host, cx),
        [DataTableEvent::CellActivated { row, column: 2 }]
    );
}

#[gpui::test]
fn data_table_header_click_and_sort_arrow(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    let at = cx.debug_bounds("t-header-1").expect("drawn").center();
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
    assert_eq!(take_events(&host, cx), [DataTableEvent::HeaderClicked(1)]);

    let header = |cx: &mut VisualTestContext| {
        (named(Role::ColumnHeader, cx).into_iter())
            .map(|node| node.label.to_string())
            .find(|label| label.starts_with("name"))
    };
    assert_eq!(header(cx).as_deref(), Some("name, not sorted"));
    table(&host, cx).update(cx, |table, cx| {
        table.set_sort(Some((1, SortState::Descending)), cx)
    });
    draw(cx);
    assert_eq!(header(cx).as_deref(), Some("name, sorted descending"));
    assert!(drawn("t-header-1-label", cx));

    // Keyboard users reach the header: Tab from the grid, then Enter.
    focus(&host, cx);
    cx.simulate_keystrokes("f19");
    cx.update(|window, cx| window.focus_next(cx));
    draw(cx);
    let ring = cx
        .debug_bounds("focus-ring")
        .expect("a focused header rings itself");
    assert!(ring.contains(&cx.debug_bounds("t-header-0").unwrap().center()));
    // GPUI clicks a focused element when Enter is released.
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    draw(cx);
    assert_eq!(take_events(&host, cx), [DataTableEvent::HeaderClicked(0)]);
}

#[gpui::test]
fn data_table_near_end_fires_once_per_growth(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    assert_eq!(take_events(&host, cx), [], "the top is far from the end");

    let table = table(&host, cx);
    table.update(cx, |table, _| table.scroll_to(9_999));
    draw(cx);
    assert_eq!(take_events(&host, cx), [DataTableEvent::NearEnd]);
    table.update(cx, |table, _| table.scroll_to(9_990));
    draw(cx);
    cx.update(|window, _| window.refresh());
    draw(cx);
    assert_eq!(take_events(&host, cx), [], "once for these rows");

    // A page more: near its end again.
    table.update(cx, |table, cx| {
        table.model_mut().rows += NEAR_END / 2;
        table.model_changed(cx);
    });
    draw(cx);
    assert_eq!(take_events(&host, cx), [DataTableEvent::NearEnd]);
    cx.update(|window, _| window.refresh());
    draw(cx);
    assert_eq!(take_events(&host, cx), []);
}

#[gpui::test]
fn data_table_copies_the_focused_cell(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    cx.update(|_, cx| ClipboardLog::install(cx, Limits::default()));
    focus(&host, cx);
    press("down down right", cx);
    press("secondary-c", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("r1c1"));
    cx.update(|_, cx| {
        let history = history(cx).expect("installed");
        let history = history.borrow();
        let entries: Vec<_> = (history.entries())
            .map(|entry| (entry.text.to_string(), entry.origin.kind))
            .collect();
        assert_eq!(entries, [("r1c1".to_owned(), OriginKind::Copy)]);
    });

    // A focused column the model drops moves to its last.
    table(&host, cx).update(cx, |table, cx| {
        table.model_mut().columns = 1;
        table.model_changed(cx);
    });
    assert_eq!(focused(&host, cx), Some((1, 0)));
    press("secondary-c", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("r1c0"));
}

#[gpui::test]
fn data_table_cells_are_named_for_assistive_technology(cx: &mut TestAppContext) {
    let (host, cx) = host(cx);
    focus(&host, cx);
    press("down right", cx);

    let tables = named(Role::Table, cx);
    assert_eq!(tables[0].label.as_ref(), "Numbers");
    let rows = named(Role::Row, cx);
    let first = rows.iter().find(|row| row.label.as_ref() == "Row 1");
    let first = first.expect("row 1 is named");
    assert_eq!(first.states.position_in_set, Some(1));
    assert_eq!(first.states.size_of_set, Some(10_000));

    let cells = named(Role::Cell, cx);
    let cell = |label: &str| cells.iter().find(|cell| cell.label.as_ref() == label);
    let focused = cell("name: r0c1, row 1").expect("the focused cell");
    assert_eq!(focused.states.selected, Some(true));
    let other = cell("score: r2c2, row 3").expect("another cell");
    assert_eq!(other.states.selected, Some(false));

    let headers: Vec<String> = (named(Role::ColumnHeader, cx).into_iter())
        .map(|node| node.label.to_string())
        .collect();
    assert_eq!(
        headers,
        ["id, not sorted", "name, not sorted", "score, not sorted"]
    );
}

/// Overscrolled either way, or narrowed while scrolled, the header stays
/// over its column.
#[gpui::test]
fn data_table_header_follows_the_clamped_horizontal_scroll(cx: &mut TestAppContext) {
    let mut model = Numbers::new(50);
    model.wide = Some(30);
    let (host, cx) = host_of(model, px(200.), cx);
    let aligned = |cx: &mut VisualTestContext| {
        for column in 0..3 {
            let header = left(&format!("t-header-{column}"), cx);
            let cell = left(&format!("t-cell-0-{column}"), cx);
            assert_eq!(header, cell, "column {column}");
        }
    };
    aligned(cx);
    let at = cx.debug_bounds("t-cell-1-0").expect("drawn").center();
    let wheel = |x: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(x), px(0.))),
            ..ScrollWheelEvent::default()
        });
        draw(cx);
    };
    let start = left("t-cell-0-0", cx);
    wheel(-100_000., cx);
    assert!(left("t-cell-0-0", cx) < start, "scrolled right");
    aligned(cx);
    wheel(100_000., cx);
    assert_eq!(left("t-cell-0-0", cx), start, "back at the start");
    aligned(cx);

    wheel(-100_000., cx);
    table(&host, cx).update(cx, |table, cx| {
        let mut narrower = Numbers::new(50);
        narrower.wide = Some(2);
        table.set_model(narrower, cx);
    });
    draw(cx);
    draw(cx);
    aligned(cx);
}

/// A header or cell over the widest a column gets is cut with an
/// ellipsis, and its tooltip has the whole text.
#[gpui::test]
fn data_table_clipped_text_has_a_tooltip(cx: &mut TestAppContext) {
    let mut model = Numbers::new(5);
    model.long_header = true;
    model.wide = Some(60);
    let (host, cx) = host_of(model, px(2_000.), cx);
    let _ = host;
    let hover = |selector: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        draw(cx);
        shown_tooltip()
    };
    assert_eq!(
        hover("t-header-1", cx).as_deref(),
        Some("a header far longer than forty display columns")
    );
    assert_eq!(hover("t-cell-0-0", cx), Some("w".repeat(60)));
}

/// Text over the widest is cut between graphemes, so a composed emoji is
/// never split, by the model's widths.
#[test]
fn data_table_clips_between_graphemes() {
    let coder = "👩\u{200d}💻";
    let text = coder.repeat(30);
    // Two columns each, as a wide-character model measures them.
    let wide = |text: &str| text.chars().filter(|ch| *ch != '\u{200d}').count();
    let (shown, was) = clipped(&text, wide);
    assert!(was);
    assert_eq!(
        shown.as_ref(),
        format!("{}…", coder.repeat((MAX_WIDTH - 1) / 2))
    );
    // 20 of them, 40 columns, fit.
    assert_eq!(
        clipped(&coder.repeat(20), wide),
        (coder.repeat(20).into(), false)
    );
    // Line breaks show as spaces.
    assert_eq!(clipped("a\r\nb", wide), ("a b".into(), false));
}

/// A row past the first measured that widens a column, drawn after a
/// scroll, brings a frame of its own: the header and the cells line up
/// again with nothing else to draw one.
#[gpui::test]
fn data_table_widths_grown_while_drawing_draw_again(cx: &mut TestAppContext) {
    let mut model = Numbers::new(3_000);
    model.wide = Some(30);
    model.wide_from = 2_500;
    let (host, cx) = host_of(model, px(2_000.), cx);
    table(&host, cx).update(cx, |table, _| table.scroll_to(2_600));
    // One frame, then only what it leaves pending.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    let row = (2_500..2_700)
        .find(|row| drawn(&format!("t-cell-{row}-0"), cx))
        .expect("a wide row is drawn");
    for column in 0..3 {
        let header = left(&format!("t-header-{column}"), cx);
        let cell = left(&format!("t-cell-{row}-{column}"), cx);
        assert_eq!(header, cell, "column {column}");
    }
}
