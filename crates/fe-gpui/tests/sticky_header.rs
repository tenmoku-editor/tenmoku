//! A host's pinned header row (`EditorView::set_sticky_header`): once
//! scrolled off it's drawn at the top with its line number, whether or not
//! `editor.sticky_scroll` is on, and a click on it reveals it.

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_gpui::{DrawnStickyRow, EditorTheme, EditorView, init};
use fe_test_support::park_then_draw;
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, px, size};

/// A header row and 300 rows of a table, none indented.
fn table() -> String {
    let mut text = String::from("name,size,kind\n");
    for n in 0..300 {
        text.push_str(&format!("file_{n},{n},plain\n"));
    }
    text
}

/// An editor on [`table`] as a CSV file, 800 × 400, with sticky scroll
/// `sticky_scroll`, focused and drawn.
fn editor(
    sticky_scroll: bool,
    cx: &mut TestAppContext,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    editor_on(
        table(),
        "table.csv".into(),
        move |theme| theme.sticky_scroll.enabled = sticky_scroll,
        cx,
    )
}

/// An editor on `text` as file `name`, 800 × 400, in a theme `configure`
/// sets, focused and drawn.
fn editor_on(
    text: String,
    name: String,
    configure: impl FnOnce(&mut EditorTheme) + 'static,
    cx: &mut TestAppContext,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    cx.update(init);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(&text), Some(name.into()));
        let mut theme = EditorTheme::default_dark(cx);
        configure(&mut theme);
        EditorView::new(model, theme, cx)
    });
    cx.simulate_resize(size(px(800.), px(400.)));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    park_then_draw(cx);
    (view, cx)
}

fn scroll_to(view: &Entity<EditorView>, top: f32, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| view.set_scroll_top(top, cx));
    park_then_draw(cx);
}

fn pinned(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<DrawnStickyRow> {
    view.read_with(cx, |view, _| view.drawn_sticky_rows())
}

fn pinned_rows(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<u32> {
    pinned(view, cx).iter().map(|row| row.buffer_row).collect()
}

/// Row 0 pinned alone at the top of a view scrolled 100 rows, over row
/// 100's place, with its line number left of its text.
fn assert_header_pinned(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    let rows = pinned(view, cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.buffer_row, 0);
    let top_row = view.update(cx, |view, _| {
        let start = view.model().text().row_start(100);
        view.caret_bounds_at(start).expect("row 100 laid out")
    });
    assert_eq!(row.bounds.top(), top_row.top());
    assert_eq!(row.text_origin.x, top_row.left());
    let (number, at) = row.number.clone().expect("a line number");
    assert_eq!(number.as_ref(), "1");
    assert!(at.right() <= row.text_origin.x, "{at:?} left of the text");
    assert!(row.bounds.left() <= at.left());
}

#[gpui::test]
fn the_header_is_pinned_with_sticky_scroll_off(cx: &mut TestAppContext) {
    let (view, cx) = editor(false, cx);
    scroll_to(&view, 100., cx);
    assert!(pinned(&view, cx).is_empty(), "none pinned unasked");

    view.update(cx, |view, cx| {
        view.set_sticky_header(Some(0..1));
        cx.notify();
    });
    park_then_draw(cx);
    assert_header_pinned(&view, cx);

    // At the top, row 0 shows as itself.
    scroll_to(&view, 0., cx);
    assert!(pinned(&view, cx).is_empty());
    // And none once the host clears it.
    view.update(cx, |view, _| view.set_sticky_header(None));
    scroll_to(&view, 100., cx);
    assert!(pinned(&view, cx).is_empty());
}

#[gpui::test]
fn the_header_is_pinned_with_sticky_scroll_on(cx: &mut TestAppContext) {
    let (view, cx) = editor(true, cx);
    view.update(cx, |view, _| view.set_sticky_header(Some(0..1)));
    scroll_to(&view, 100., cx);
    assert_header_pinned(&view, cx);
}

#[gpui::test]
fn the_pinned_header_keeps_its_padding(cx: &mut TestAppContext) {
    let (view, cx) = editor(false, cx);
    view.update(cx, |view, _| view.set_sticky_header(Some(0..1)));
    scroll_to(&view, 100., cx);
    let plain = pinned(&view, cx).remove(0).text_width;
    // An em, on the row at the top: row 0 is scrolled off.
    let em = view.update(cx, |view, _| {
        let start = view.model().text().row_start(100);
        let mut at = |offset| view.caret_bounds_at(offset).expect("laid out").left();
        let first = at(start);
        at(start + 1) - first
    });
    // Padding after `name` and `size`, as a table lines up its columns.
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_virtual_padding(version, vec![(4, 3), (9, 2)]);
        cx.notify();
    });
    park_then_draw(cx);
    let padded = pinned(&view, cx).remove(0).text_width;
    assert!(
        (padded - plain - em * 5.).abs() < px(0.01),
        "{plain:?} {padded:?} {em:?}"
    );
}

#[gpui::test]
fn a_click_on_the_header_reveals_it(cx: &mut TestAppContext) {
    let (view, cx) = editor(false, cx);
    view.update(cx, |view, _| {
        let start = view.model().text().row_start(150);
        view.model_mut().set_cursor(start);
        view.set_sticky_header(Some(0..1));
    });
    scroll_to(&view, 100., cx);
    let row = pinned(&view, cx).remove(0);
    cx.simulate_click(row.bounds.center(), Modifiers::none());
    park_then_draw(cx);
    park_then_draw(cx);
    let (head, top) = view.read_with(cx, |view, _| {
        (view.model().primary_selection().head(), view.scroll_top())
    });
    assert_eq!(head, 0, "the caret goes to the header");
    assert_eq!(top, 0., "the view scrolls back to it");
    assert!(pinned(&view, cx).is_empty());
}

#[gpui::test]
fn a_scope_above_the_header_stacks_under_it(cx: &mut TestAppContext) {
    // One indented block from row 0, the header row inside it.
    let mut text = String::from("outer:\n");
    for n in 0..300 {
        text.push_str(&format!("    row {n}\n"));
    }
    let (view, cx) = editor_on(text, "notes.txt".into(), |_| {}, cx);
    view.update(cx, |view, _| view.set_sticky_header(Some(10..11)));
    // Above the header, the block's row is pinned as ever.
    scroll_to(&view, 5., cx);
    assert_eq!(pinned_rows(&view, cx), [0]);
    // Past it, the header, then the block's row under it.
    scroll_to(&view, 100., cx);
    let rows = pinned(&view, cx);
    let order: Vec<u32> = rows.iter().map(|row| row.buffer_row).collect();
    assert_eq!(order, [10, 0]);
    assert_eq!(
        rows[1].bounds.top() - rows[0].bounds.top(),
        rows[0].bounds.size.height
    );
}

#[gpui::test]
fn a_scope_on_the_header_row_is_pinned_until_the_header_is(cx: &mut TestAppContext) {
    // Two nested blocks, from row 0 and row 10; the header is row 10.
    let mut text = String::from("outer:\n");
    for n in 1..10 {
        text.push_str(&format!("    row {n}\n"));
    }
    text.push_str("    inner:\n");
    for n in 11..300 {
        text.push_str(&format!("        row {n}\n"));
    }
    let (view, cx) = editor_on(text, "notes.txt".into(), |_| {}, cx);
    view.update(cx, |view, _| view.set_sticky_header(Some(10..11)));
    // Just before the header scrolls off, sticky scroll pins the inner
    // block's row under the outer's, as ever.
    scroll_to(&view, 9.5, cx);
    assert_eq!(pinned_rows(&view, cx), [0, 10]);
    // Once it has, the header comes first, once.
    scroll_to(&view, 10.5, cx);
    assert_eq!(pinned_rows(&view, cx), [10, 0]);
}

#[gpui::test]
fn a_header_taller_than_the_band_is_cut_to_it(cx: &mut TestAppContext) {
    let (view, cx) = editor_on(
        table(),
        "table.csv".into(),
        |theme| theme.sticky_scroll.max_line_count = 2,
        cx,
    );
    view.update(cx, |view, _| view.set_sticky_header(Some(0..5)));
    scroll_to(&view, 100., cx);
    assert_eq!(pinned_rows(&view, cx), [0, 1]);
}

#[gpui::test]
fn a_two_row_header_stays_whole_to_the_last_row(cx: &mut TestAppContext) {
    let (view, cx) = editor(false, cx);
    view.update(cx, |view, _| view.set_sticky_header(Some(0..2)));
    let last = view.read_with(cx, |view, _| view.model().text().row_count() - 1);
    // Part way into a row, and with the last row at the top: both rows,
    // a row apart, from the top.
    for top in [150.5, last as f32 - 0.5, last as f32] {
        scroll_to(&view, top, cx);
        let rows = pinned(&view, cx);
        let order: Vec<u32> = rows.iter().map(|row| row.buffer_row).collect();
        assert_eq!(order, [0, 1], "scrolled to {top}");
        let height = rows[0].bounds.size.height;
        assert_eq!(rows[1].bounds.top() - rows[0].bounds.top(), height);
    }
}

#[gpui::test]
fn a_long_header_keeps_the_padding_before_its_slice(cx: &mut TestAppContext) {
    // Row 0 longer than a shaped row, and row 110 the same, both padded
    // after each of their first 50 cells; the view scrolled far right.
    let cells: Vec<String> = (0..2000).map(|n| format!("c{n:05}")).collect();
    let long = cells.join(",");
    let mut text = String::new();
    for n in 0..300 {
        match n {
            0 | 110 => text.push_str(&long),
            _ => text.push_str(&format!("file_{n},{n},plain")),
        }
        text.push('\n');
    }
    let (view, cx) = editor_on(
        text,
        "table.csv".into(),
        |theme| {
            theme.sticky_scroll.enabled = false;
            theme.sticky_scroll.scroll_with_editor = true;
        },
        cx,
    );
    let row_110 = view.read_with(cx, |view, _| view.model().text().row_start(110));
    let commas = (0..50).map(|cell| cell * 7 + 6);
    let padding = commas.flat_map(|comma| [(comma, 2), (row_110 + comma, 2)]);
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_virtual_padding(version, padding.collect());
        view.set_sticky_header(Some(0..1));
        let far = row_110 + 1500 * 7;
        view.select_and_reveal(far..far, cx);
    });
    park_then_draw(cx);
    scroll_to(&view, 100., cx);
    let row = pinned(&view, cx).remove(0);
    assert!(row.text_start > 50 * 7, "a slice past the padding: {row:?}");
    // Its text where row 110's same text is.
    let body = view.update(cx, |view, _| view.caret_bounds_at(row_110 + row.text_start));
    let body = body.expect("row 110 laid out");
    assert!(
        (row.text_origin.x - body.left()).abs() < px(0.5),
        "{row:?} {body:?}"
    );
}
