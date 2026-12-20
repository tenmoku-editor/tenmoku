//! A navigation jump's placement ([`EditorView::select_and_reveal_near_top`]):
//! an offscreen target lands 'scrolloff' rows from the top, below sticky
//! scroll's band; one that shows already leaves the view where it is; one
//! near the end of the text stops where revealing the last row would.

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_test_support::park_then_draw;
use gpui::{Entity, Pixels, TestAppContext, VisualTestContext, px, size};

use crate::{EditorTheme, EditorView, init};

/// An editor on `text` as `name`, in an 800 × 400 window, drawn once
/// parsed.
fn editor<'a>(
    text: String,
    name: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    cx.update(init);
    let name = name.to_owned();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(&text), Some(name.into()));
        EditorView::new(model, EditorTheme::default_dark(cx), cx)
    });
    cx.simulate_resize(size(px(800.), px(400.)));
    park_then_draw(cx);
    (view, cx)
}

/// `rows` rows of plain text, `r0`, `r1`, …
fn plain(rows: u32) -> String {
    (0..rows).map(|row| format!("r{row}\n")).collect()
}

fn line_height(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    view.read_with(cx, |view, _| {
        view.layout.as_ref().expect("drawn").frame.line_height
    })
}

fn scroll_y(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    view.read_with(cx, |view, _| f32::from(view.scroll.y))
}

/// Jumps to the start of buffer row `row`, near the top, and draws.
fn jump(view: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        let start = view.model.text().row_start(row);
        view.select_and_reveal_near_top(start..start, cx);
    });
    park_then_draw(cx);
}

/// Where the text area draws buffer row `row`'s top, from the editor's.
fn row_top(view: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) -> Option<Pixels> {
    view.read_with(cx, |view, _| {
        let layout = view.layout.as_ref().expect("drawn");
        let frame = &layout.frame;
        let shown = frame.rows.iter().find(|shown| shown.buffer_row == row)?;
        Some(layout.to_window(frame.line_origin(shown)).y - layout.origin.y)
    })
}

fn scroll_off(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> u32 {
    view.read_with(cx, |view, _| view.model.scroll_off())
}

#[gpui::test]
fn an_offscreen_target_lands_scroll_off_rows_from_the_top(cx: &mut TestAppContext) {
    let (view, cx) = editor(plain(500), "notes.txt", cx);
    let line_height = line_height(&view, cx);
    let off = scroll_off(&view, cx);
    jump(&view, 200, cx);
    assert_eq!(scroll_y(&view, cx), (200 - off) as f32 * line_height);
    assert_eq!(row_top(&view, 200, cx), Some(px(off as f32 * line_height)));

    // Up too: a row above the view lands as far from the top.
    jump(&view, 100, cx);
    assert_eq!(scroll_y(&view, cx), (100 - off) as f32 * line_height);
}

#[gpui::test]
fn a_target_in_view_doesnt_scroll(cx: &mut TestAppContext) {
    let (view, cx) = editor(plain(500), "notes.txt", cx);
    let line_height = line_height(&view, cx);
    jump(&view, 200, cx);
    let before = scroll_y(&view, cx);
    // Five rows further down, well short of the bottom margin.
    jump(&view, 205, cx);
    assert_eq!(scroll_y(&view, cx), before);
    // And at the top, at the top of the text.
    jump(&view, 0, cx);
    assert_eq!(scroll_y(&view, cx), 0.);
    jump(&view, 1, cx);
    assert_eq!(scroll_y(&view, cx), 0.);
    assert_eq!(row_top(&view, 1, cx), Some(px(line_height)));
}

#[gpui::test]
fn a_target_near_the_end_clamps(cx: &mut TestAppContext) {
    let (view, cx) = editor(plain(500), "notes.txt", cx);
    let line_height = line_height(&view, cx);
    let off = scroll_off(&view, cx) as f32 * line_height;
    let (rows, height) = view.read_with(cx, |view, _| {
        let frame = &view.layout.as_ref().unwrap().frame;
        (view.model.display().row_count(), frame.height)
    });
    jump(&view, 497, cx);
    // Where going to the last row would put it: 'scrolloff' rows above the
    // bottom.
    assert_eq!(
        scroll_y(&view, cx),
        rows as f32 * line_height - height + off
    );
    let top = row_top(&view, 497, cx).expect("the target shows");
    assert!(top > px(off), "{top:?}");
    assert!(top + px(line_height + off) <= px(height), "{top:?}");
}

/// The impl's header row, 0-based.
const IMPL: u32 = 4;
/// The function's header row, two rows into the impl.
const FN: u32 = 7;

/// Rust with a 43-row function two rows into an impl (rows 4 to 52), then
/// 40 rows of constants.
fn rust() -> String {
    let mut text = String::from(
        "struct Point {\n    x: i32,\n}\n\nimpl Point {\n    const ORIGIN: i32 = 0;\n\n    fn new(x: i32) -> Self {\n",
    );
    for n in 0..40 {
        text.push_str(&format!("        let value_{n} = \"{n}\";\n"));
    }
    text.push_str("        Self { x }\n    }\n\n    fn other(&self) {}\n}\n");
    for n in 0..40 {
        text.push_str(&format!("const C_{n}: u32 = {n};\n"));
    }
    text
}

/// The buffer rows sticky scroll pins, top first, and the band's bottom
/// from the editor's top.
fn band(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (Vec<u32>, Pixels) {
    view.read_with(cx, |view, _| {
        let Some(band) = view.painted_sticky_scroll.as_ref() else {
            return (Vec::new(), px(0.));
        };
        let origin = view.layout.as_ref().expect("drawn").origin;
        let rows = band.rows.iter().map(|row| row.buffer_row).collect();
        (rows, band.bounds.bottom() - origin.y)
    })
}

#[gpui::test]
fn with_sticky_scroll_the_target_lands_below_the_band(cx: &mut TestAppContext) {
    let (view, cx) = editor(rust(), "main.rs", cx);
    let line_height = line_height(&view, cx);
    let off = scroll_off(&view, cx) as f32 * line_height;
    let target = 45;
    assert_eq!(row_top(&view, target, cx), None, "offscreen to start with");
    jump(&view, target, cx);
    let (pinned, bottom) = band(&view, cx);
    assert_eq!(pinned, [IMPL, FN]);
    assert_eq!(bottom, px(2. * line_height));
    // 'scrolloff' rows below the band, not under it.
    assert_eq!(row_top(&view, target, cx), Some(bottom + px(off)));

    // A row the band would hide doesn't count as showing: the row right
    // under the impl's header, at the band's top now.
    let hidden = view.read_with(cx, |view, _| {
        let frame = &view.layout.as_ref().unwrap().frame;
        frame.rows[0].buffer_row
    });
    jump(&view, hidden, cx);
    let (pinned, bottom) = band(&view, cx);
    assert_eq!(pinned, [IMPL, FN]);
    assert_eq!(row_top(&view, hidden, cx), Some(bottom + px(off)));
}
