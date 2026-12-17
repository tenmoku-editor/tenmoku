// SPDX-License-Identifier: Apache-2.0

//! DataTable's cell editing, on the stand-in model of `data_table.rs` with
//! column 1 editable: started by Enter, F2, typing or a double-click,
//! committed by Enter, Tab, shift-Tab or a click elsewhere, cancelled by
//! Escape, kept while scrolled away, kept in view, and named for a screen
//! reader.

use gpui::{
    Entity, Focusable as _, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, TestAppContext, TextRun, VisualTestContext, accesskit::Action, px,
};

use super::data_table::{Host, Numbers, focus, focused, host_of, named, table, take_events};
use super::{draw, press};
use crate::{DataTableEvent, Role, TextField, perform};

/// A focused table of 100 rows whose column 1 can be edited, in an active
/// window (focus events fire only there), the field's keys bound.
fn editing(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| cx.bind_keys(TextField::key_bindings(false)));
    let mut model = Numbers::new(100);
    model.editable = Some(1);
    let (host, cx) = host_of(model, px(600.), cx);
    cx.update(|window, _| window.activate_window());
    focus(&host, cx);
    take_events(&host, cx);
    (host, cx)
}

/// Focuses the cell at `row`, column 1, from none.
fn focus_row(row: usize, host: &Entity<Host>, cx: &mut VisualTestContext) {
    press("down right", cx);
    for _ in 0..row {
        press("down", cx);
    }
    assert_eq!(focused(host, cx), Some((row, 1)));
    take_events(host, cx);
}

/// Presses `key` and lets it go: GPUI clicks a focused button on Enter's
/// key-up.
fn tap(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
    draw(cx);
}

/// The open editor's cell, text and selected bytes.
fn editor(
    host: &Entity<Host>,
    cx: &mut VisualTestContext,
) -> Option<((usize, usize), String, std::ops::Range<usize>)> {
    let (cell, field) = table(host, cx).read_with(cx, |table, _| table.editor())?;
    let (text, selected) = field.read_with(cx, |field, _| {
        (field.value().to_string(), field.selected_range())
    });
    Some((cell, text, selected))
}

/// Whether the open editor's field has the focus.
fn field_focused(host: &Entity<Host>, cx: &mut VisualTestContext) -> bool {
    let Some((_, field)) = table(host, cx).read_with(cx, |table, _| table.editor()) else {
        return false;
    };
    cx.update(|window, cx| field.focus_handle(cx).is_focused(window))
}

fn table_focused(host: &Entity<Host>, cx: &mut VisualTestContext) -> bool {
    let table = table(host, cx);
    cx.update(|window, cx| table.focus_handle(cx).is_focused(window))
}

/// Clicks at `at` as the `count`th click of a run.
fn click(at: Point<Pixels>, count: usize, cx: &mut VisualTestContext) {
    cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: at,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: count,
    });
    draw(cx);
}

fn edited(row: usize, column: usize, text: &str) -> DataTableEvent {
    DataTableEvent::CellEdited {
        row,
        column,
        text: text.into(),
    }
}

#[gpui::test]
fn data_table_edit_starts_from_enter_f2_typing_and_double_click(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    focus_row(2, &host, cx);

    tap("enter", cx);
    assert_eq!(editor(&host, cx), Some(((2, 1), "r2c1".into(), 0..4)));
    assert!(field_focused(&host, cx));
    tap("escape", cx);
    assert_eq!(editor(&host, cx), None);

    tap("f2", cx);
    assert_eq!(editor(&host, cx), Some(((2, 1), "r2c1".into(), 0..4)));
    tap("escape", cx);

    // A typed character takes the text's place, and typing goes on.
    press("x", cx);
    assert_eq!(editor(&host, cx), Some(((2, 1), "x".into(), 1..1)));
    cx.simulate_input("y");
    draw(cx);
    assert_eq!(editor(&host, cx), Some(((2, 1), "xy".into(), 2..2)));
    // Wider than the column once its text needs it.
    let column = cx.debug_bounds("t-cell-2-1").expect("drawn").size.width;
    cx.simulate_input(&"w".repeat(20));
    draw(cx);
    let (_, field) = table(&host, cx)
        .read_with(cx, |table, _| table.editor())
        .unwrap();
    let line = field
        .read_with(cx, |field, _| field.last_bounds())
        .expect("drawn");
    assert!(line.size.width > column, "{line:?} over {column:?}");
    tap("escape", cx);

    // A double-click puts the caret at the click: just after "r2" here.
    let cell = cx.debug_bounds("t-cell-2-1").expect("drawn");
    let look = table(&host, cx).read_with(cx, |table, _| table.look().clone());
    let r2 = cx.update(|window, _| {
        let run = TextRun {
            len: 2,
            font: look.font.clone(),
            color: look.text,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = (window.text_system()).shape_line("r2".into(), look.font_size, &[run], None);
        line.width()
    });
    // The cell's text is inset 4 pixels.
    let at = Point::new(cell.left() + px(4.) + r2 + px(1.), cell.center().y);
    click(at, 1, cx);
    click(at, 2, cx);
    assert_eq!(editor(&host, cx), Some(((2, 1), "r2c1".into(), 2..2)));
    assert!(field_focused(&host, cx));
    assert!(
        !(take_events(&host, cx).iter()).any(|event| matches!(
            event,
            DataTableEvent::CellActivated { .. } | DataTableEvent::CellEdited { .. }
        )),
        "an edit starts in place of activating, and Escape sends nothing"
    );
    // The editor takes its own clicks.
    click(at, 1, cx);
    assert!(field_focused(&host, cx));
}

#[gpui::test]
fn data_table_edit_commits_and_moves(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    focus_row(2, &host, cx);

    // Enter commits and moves down.
    tap("enter", cx);
    press("z", cx);
    tap("enter", cx);
    assert_eq!(editor(&host, cx), None);
    assert!(table_focused(&host, cx));
    assert_eq!(focused(&host, cx), Some((3, 1)));
    assert_eq!(
        take_events(&host, cx),
        [
            edited(2, 1, "z"),
            DataTableEvent::FocusMoved { row: 3, column: 1 }
        ]
    );

    // Tab right, shift-Tab left.
    press("a", cx);
    tap("tab", cx);
    assert_eq!(focused(&host, cx), Some((3, 2)));
    assert_eq!(take_events(&host, cx)[0], edited(3, 1, "a"));
    press("left", cx);
    press("b", cx);
    tap("shift-tab", cx);
    assert_eq!(focused(&host, cx), Some((3, 0)));
    assert!(table_focused(&host, cx));
    assert!(take_events(&host, cx).contains(&edited(3, 1, "b")));

    // At the row's end, Tab wraps to the next row's start.
    table(&host, cx).update(cx, |table, cx| {
        table.model_mut().columns = 2;
        table.model_changed(cx);
    });
    press("right", cx);
    press("c", cx);
    tap("tab", cx);
    assert_eq!(focused(&host, cx), Some((4, 0)));
    assert!(take_events(&host, cx).contains(&edited(3, 1, "c")));

    // A click on another cell commits.
    press("right", cx);
    press("d", cx);
    let at = cx.debug_bounds("t-cell-6-0").expect("drawn").center();
    click(at, 1, cx);
    assert_eq!(editor(&host, cx), None);
    assert_eq!(focused(&host, cx), Some((6, 0)));
    assert!(table_focused(&host, cx));
    assert!(take_events(&host, cx).contains(&edited(4, 1, "d")));
}

#[gpui::test]
fn data_table_edit_escape_cancels(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    focus_row(2, &host, cx);
    press("x", cx);
    assert!(field_focused(&host, cx));
    tap("escape", cx);
    assert_eq!(editor(&host, cx), None);
    assert!(table_focused(&host, cx));
    assert_eq!(focused(&host, cx), Some((2, 1)));
    assert_eq!(take_events(&host, cx), []);
}

#[gpui::test]
fn data_table_edit_unchanged_text_sends_nothing(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    focus_row(2, &host, cx);
    tap("enter", cx);
    tap("enter", cx);
    assert_eq!(focused(&host, cx), Some((3, 1)), "it still moves");
    assert_eq!(
        take_events(&host, cx),
        [DataTableEvent::FocusMoved { row: 3, column: 1 }]
    );

    // Changed, then changed back.
    press("x", cx);
    press("backspace", cx);
    cx.simulate_input("r3c1");
    draw(cx);
    tap("tab", cx);
    assert_eq!(
        take_events(&host, cx),
        [DataTableEvent::FocusMoved { row: 3, column: 2 }]
    );
}

#[gpui::test]
fn data_table_read_only_cells_activate_as_before(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    press("down down down", cx);
    assert_eq!(focused(&host, cx), Some((2, 0)));
    take_events(&host, cx);

    tap("enter", cx);
    assert_eq!(
        take_events(&host, cx),
        [DataTableEvent::CellActivated { row: 2, column: 0 }]
    );
    tap("f2", cx);
    press("x", cx);
    assert_eq!(editor(&host, cx), None);
    assert_eq!(take_events(&host, cx), []);

    let at = cx.debug_bounds("t-cell-4-0").expect("drawn").center();
    click(at, 1, cx);
    click(at, 2, cx);
    assert_eq!(editor(&host, cx), None);
    assert_eq!(
        take_events(&host, cx),
        [
            DataTableEvent::FocusMoved { row: 4, column: 0 },
            DataTableEvent::CellActivated { row: 4, column: 0 }
        ]
    );
}

#[gpui::test]
fn data_table_edit_field_is_named_for_assistive_technology(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    // A cell that can be edited is described so; the others aren't.
    let cells = named(Role::Cell, cx);
    let cell = |label: &str| {
        let cell = cells.iter().find(|cell| cell.label.as_ref() == label);
        cell.expect(label).clone()
    };
    let editable = cell("name: r2c1, row 3");
    assert_eq!(editable.states.description.as_deref(), Some("editable"));
    let read_only = cell("id: r2c0, row 3");
    assert_eq!(read_only.states.description, None);
    // What an adapter reads of such a cell: AccessKit's read-only state
    // isn't one a cell has, so the description says it.
    let read = adapter_reads("name: r2c1, row 3", "editable");
    assert_eq!(read, (Some("editable".to_owned()), false));

    // A screen reader's press on it opens its editor, named for the cell;
    // a read-only cell has no press of its own (GPUI's click focuses it).
    assert!(!cx.update(|window, cx| perform(window, &read_only.id, Action::Click, cx)));
    assert!(cx.update(|window, cx| perform(window, &editable.id, Action::Click, cx)));
    draw(cx);
    assert_eq!(editor(&host, cx), Some(((2, 1), "r2c1".into(), 0..4)));
    assert_eq!(focused(&host, cx), Some((2, 1)));
    assert!(field_focused(&host, cx));
    let fields = named(Role::TextInput, cx);
    let labels: Vec<_> = fields.iter().map(|node| node.label.as_ref()).collect();
    assert!(labels.contains(&"name, row 3"), "{labels:?}");
}

/// A cell named `label` and described `description`, loaded as a platform
/// adapter loads it: its description, and whether it says it's read-only.
fn adapter_reads(label: &str, description: &str) -> (Option<String>, bool) {
    use gpui::accesskit::{self, NodeId, TreeId, TreeUpdate};
    let (root_id, cell_id) = (NodeId(0), NodeId(1));
    let mut cell = accesskit::Node::new(Role::Cell);
    cell.set_label(label);
    cell.set_description(description);
    let mut root = accesskit::Node::new(Role::Window);
    root.set_children(vec![cell_id]);
    let tree = accesskit_consumer::Tree::new(
        TreeUpdate {
            nodes: vec![(root_id, root), (cell_id, cell)],
            tree: Some(accesskit::Tree::new(root_id)),
            tree_id: TreeId::ROOT,
            focus: cell_id,
        },
        true,
    );
    let state = tree.state();
    let node = state.focus().expect("the cell is focused");
    (
        node.description(),
        node.is_read_only_supported() && node.is_read_only(),
    )
}

/// Near the table's right edge, and scrolled sideways, the field reaches no
/// further than the rows show, so its caret stays in view as it's typed
/// past.
#[gpui::test]
fn data_table_edit_field_stays_in_view_at_the_right_edge(cx: &mut TestAppContext) {
    cx.update(|cx| cx.bind_keys(TextField::key_bindings(false)));
    let mut model = Numbers::new(100);
    model.editable = Some(1);
    model.wide = Some(30);
    let width = px(200.);
    let (host, cx) = host_of(model, width, cx);
    cx.update(|window, _| window.activate_window());
    focus(&host, cx);
    // Column 1 starts beyond the 200 pixels shown: focusing it scrolls.
    focus_row(2, &host, cx);
    press("x", cx);
    cx.simulate_input(&"y".repeat(40));
    draw(cx);
    let (_, field) = table(&host, cx)
        .read_with(cx, |table, _| table.editor())
        .unwrap();
    let (line, caret) = field.read_with(cx, |field, _| {
        let caret = field.point_for_offset(field.value().len());
        (field.last_bounds().expect("drawn"), caret.expect("drawn"))
    });
    assert!(line.right() <= width, "{line:?}");
    assert!(
        caret.x > line.left() && caret.x <= line.right(),
        "{caret:?} in {line:?}"
    );
}

/// A click on the part of a cell the field doesn't cover commits and
/// focuses that cell; one on the part it covers stays in the field.
#[gpui::test]
fn data_table_edit_click_beside_the_field_commits(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    focus_row(2, &host, cx);
    // Ten characters: wider than column 1, short of column 2's end.
    press("x", cx);
    cx.simulate_input(&"y".repeat(9));
    draw(cx);
    let (_, field) = table(&host, cx)
        .read_with(cx, |table, _| table.editor())
        .unwrap();
    let line = field.read_with(cx, |field, _| field.last_bounds().expect("drawn"));
    let next = cx.debug_bounds("t-cell-2-2").expect("drawn");
    assert!(line.right() > next.left() && line.right() < next.right() - px(10.));

    click(Point::new(line.right() - px(2.), next.center().y), 1, cx);
    assert!(field_focused(&host, cx), "a click in the field stays there");
    assert_eq!(take_events(&host, cx), []);

    click(Point::new(next.right() - px(4.), next.center().y), 1, cx);
    assert_eq!(editor(&host, cx), None);
    assert_eq!(focused(&host, cx), Some((2, 2)));
    assert_eq!(
        take_events(&host, cx),
        [
            edited(2, 1, &format!("x{}", "y".repeat(9))),
            DataTableEvent::FocusMoved { row: 2, column: 2 }
        ]
    );
}

/// Scrolled away and back, the edit goes on.
#[gpui::test]
fn data_table_edit_survives_scrolling(cx: &mut TestAppContext) {
    let (host, cx) = editing(cx);
    let table = table(&host, cx);
    // As kiln's focus keeper does, focus lost goes back to the table.
    let back = cx.update(|_, cx| table.focus_handle(cx));
    let _lost = cx.update(|window, cx| {
        host.update(cx, |_, cx| {
            cx.on_focus_lost(window, move |_, window, cx| window.focus(&back, cx))
        })
    });
    focus_row(2, &host, cx);
    press("x", cx);
    table.update(cx, |table, _| table.scroll_to(90));
    draw(cx);
    draw(cx);
    assert!(field_focused(&host, cx));
    assert_eq!(editor(&host, cx), Some(((2, 1), "x".into(), 1..1)));

    table.update(cx, |table, _| table.scroll_to(0));
    draw(cx);
    cx.simulate_input("y");
    tap("enter", cx);
    assert!(take_events(&host, cx).contains(&edited(2, 1, "xy")));
}
