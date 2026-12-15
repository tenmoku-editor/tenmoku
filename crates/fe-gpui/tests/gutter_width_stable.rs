//! The gutter keeps its width while a file is open (T2119 motion 5): a digit
//! is reserved from 90% of the row count's next power of ten, and deleting
//! rows gives none back, so the text never moves sideways and soft wrap
//! never rewraps as a file crosses 1000 or 10000 rows.

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_gpui::{EditorTheme, EditorView};
use fe_test_support::{draw_then_park, press};
use gpui::{Entity, Focusable as _, Pixels, TestAppContext, VisualTestContext, px, size};

/// A focused editor on `rows` rows, the first `first`, drawn once, the caret
/// at the start.
fn editor<'a>(
    rows: usize,
    first: &str,
    soft_wrap: bool,
    cx: &'a mut TestAppContext,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let text = format!("{first}{}", "\nx".repeat(rows - 1));
    cx.update(fe_gpui::init);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut model = EditorModel::new(Buffer::new(&text), None);
        model.set_soft_wrap(soft_wrap);
        EditorView::new(model, EditorTheme::default_dark(cx), cx)
    });
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    cx.run_until_parked();
    draw_then_park(cx);
    (view, cx)
}

/// Where the last frame drew the gutter's columns, left to right, and the
/// text's origin.
fn gutter(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> (Vec<(Pixels, Pixels)>, Pixels) {
    view.read_with(cx, |view, _| {
        let drawn = view.drawn_gutter().expect("drawn");
        let columns = std::iter::once(&drawn.lane)
            .chain(&drawn.columns)
            .map(|column| (column.origin.x, column.size.width))
            .collect();
        (columns, drawn.text_left)
    })
}

fn rows(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> u32 {
    view.read_with(cx, |view, _| view.model().text().row_count())
}

fn edit(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    edit: impl FnOnce(&mut EditorModel),
) {
    view.update(cx, |view, cx| {
        edit(view.model_mut());
        cx.notify();
    });
    cx.run_until_parked();
    draw_then_park(cx);
}

fn enter_keeps_the_gutter(before: u32, cx: &mut TestAppContext) {
    let (view, cx) = editor(before as usize, "x", false, cx);
    let drawn = gutter(&view, cx);
    press("enter", cx);
    assert_eq!(rows(&view, cx), before + 1);
    assert_eq!(gutter(&view, cx), drawn, "{before} rows");
}

#[gpui::test]
fn a_1000th_row_leaves_the_gutter_and_the_text_where_they_are(cx: &mut TestAppContext) {
    enter_keeps_the_gutter(999, cx);
}

/// Five digits outgrow the design's column, where 4 still fit it.
#[gpui::test]
fn a_10000th_row_leaves_the_gutter_and_the_text_where_they_are(cx: &mut TestAppContext) {
    enter_keeps_the_gutter(9999, cx);
}

fn deleting_undoing_and_redoing_keeps_the_gutter(over: u32, cx: &mut TestAppContext) {
    let (view, cx) = editor(over as usize, "x", false, cx);
    let drawn = gutter(&view, cx);

    // Joins the first two rows.
    press("down", cx);
    press("backspace", cx);
    assert_eq!(rows(&view, cx), over - 1);
    assert_eq!(gutter(&view, cx), drawn, "deleted");

    edit(&view, cx, |model| {
        model.undo().unwrap();
    });
    assert_eq!(rows(&view, cx), over);
    assert_eq!(gutter(&view, cx), drawn, "undone");

    edit(&view, cx, |model| {
        model.redo().unwrap();
    });
    assert_eq!(rows(&view, cx), over - 1);
    assert_eq!(gutter(&view, cx), drawn, "redone");

    // Well below the 90% that reserves the digit.
    edit(&view, cx, |model| {
        model.select_all();
        model.backspace();
    });
    assert_eq!(rows(&view, cx), 1);
    assert_eq!(gutter(&view, cx), drawn, "emptied");
}

#[gpui::test]
fn deleting_back_to_999_rows_keeps_the_width(cx: &mut TestAppContext) {
    deleting_undoing_and_redoing_keeps_the_gutter(1000, cx);
}

#[gpui::test]
fn deleting_back_to_9999_rows_keeps_the_width(cx: &mut TestAppContext) {
    deleting_undoing_and_redoing_keeps_the_gutter(10_000, cx);
}

fn typing_past_does_not_rewrap(before: u32, cx: &mut TestAppContext) {
    let long = "word ".repeat(200);
    let (view, cx) = editor(before as usize, &long, true, cx);
    let wrapped = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            let display = view.model().display();
            (display.wrap_width(), display.row_count())
        })
    };
    // Wrap width is in whole ems, so a gutter a few pixels wider only
    // rewraps at some window widths: try each pixel across more than an em.
    let height = cx.update(|window, _| window.viewport_size().height);
    for window_width in 600..612 {
        cx.simulate_resize(size(px(window_width as f32), height));
        cx.run_until_parked();
        draw_then_park(cx);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        let (width, display_rows) = wrapped(&view, cx);
        assert!(display_rows > before, "the first row wraps");

        press("enter", cx);
        assert_eq!(rows(&view, cx), before + 1);
        assert_eq!(
            wrapped(&view, cx),
            (width, display_rows + 1),
            "{before} rows, {window_width} px wide"
        );
        edit(&view, cx, |model| {
            model.undo().unwrap();
        });
        assert_eq!(rows(&view, cx), before);
    }
}

#[gpui::test]
fn typing_past_row_999_does_not_rewrap(cx: &mut TestAppContext) {
    typing_past_does_not_rewrap(999, cx);
}

#[gpui::test]
fn typing_past_row_9999_does_not_rewrap(cx: &mut TestAppContext) {
    typing_past_does_not_rewrap(9999, cx);
}

/// An edit through another view of the buffer that crosses the reservation
/// is wrapped for and painted with the same gutter in the first frame that
/// sees it.
#[gpui::test]
fn an_edit_through_another_view_wraps_for_the_gutter_it_paints(cx: &mut TestAppContext) {
    let long = "word ".repeat(200);
    for window_width in 600..612 {
        let (view, cx) = editor(8999, &long, true, cx);
        cx.simulate_resize(size(px(window_width as f32), px(400.)));
        draw_then_park(cx);
        let mut other = view.read_with(cx, |view, _| view.model().split());
        other.sync_display();
        other.insert("\n");
        let wrap_width = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                view.read(cx).model().display().wrap_width()
            })
        };
        let first = wrap_width(cx);
        assert_eq!(rows(&view, cx), 9000);
        assert_eq!(wrap_width(cx), first, "{window_width} px wide");
    }
}
