//! Virtual padding (`EditorView::set_virtual_padding`) in a headless
//! window: blank columns at a buffer offset that widen its row, which the
//! caret, clicks and copy treat as not text (a click there leaving each
//! caret at the nearer edge, a composition's caret its own), held apart
//! from inlay hints, and following edits.

use fe_buffer::{Buffer, Origin};
use fe_editor::EditorModel;
use fe_gpui::{EditorTheme, EditorView, InlayHint, init};
use fe_test_support::{park_then_draw, press};
use gpui::{
    Bounds, Entity, EntityInputHandler as _, Focusable as _, Modifiers, Pixels, TestAppContext,
    VisualTestContext, point, px,
};

/// Two rows of a table; the padding goes before the first comma.
const TEXT: &str = "ab,cd\nef,gh\n";
const COMMA: usize = 2;
const COLUMNS: u32 = 3;

fn editor(cx: &mut TestAppContext) -> (Entity<EditorView>, &mut VisualTestContext) {
    cx.update(init);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let model = EditorModel::new(Buffer::new(TEXT), None);
        EditorView::new(model, EditorTheme::default_dark(cx), cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    park_then_draw(cx);
    (view, cx)
}

fn pad(view: &Entity<EditorView>, padding: Vec<(usize, u32)>, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_virtual_padding(version, padding);
        cx.notify();
    });
    park_then_draw(cx);
}

/// Where the last frame drew the caret at `offset`.
fn caret(view: &Entity<EditorView>, offset: usize, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    view.update(cx, |view, _| view.caret_bounds_at(offset))
        .expect("laid out")
}

fn em(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Pixels {
    caret(view, 1, cx).left() - caret(view, 0, cx).left()
}

fn head(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.model().primary_selection().head())
}

/// Equal to within a hair of a pixel: boxes are sums of float widths.
fn assert_near(left: Pixels, right: Pixels) {
    assert!((left - right).abs() < px(0.01), "{left:?} != {right:?}");
}

#[gpui::test]
fn padding_widens_its_row_by_its_columns(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let em = em(&view, cx);
    let (at, past, below) = (
        caret(&view, COMMA, cx).left(),
        caret(&view, COMMA + 1, cx).left(),
        caret(&view, TEXT.find('\n').unwrap() + 1 + COMMA + 1, cx).left(),
    );
    pad(&view, vec![(COMMA, COLUMNS)], cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.virtual_padding()),
        [(COMMA, COLUMNS)]
    );
    // The caret at its offset stays before it; the text from there on is
    // its columns further right, and the next row isn't.
    assert_near(caret(&view, COMMA, cx).left(), at);
    assert_near(
        caret(&view, COMMA + 1, cx).left(),
        past + em * COLUMNS as f32,
    );
    let next_row = TEXT.find('\n').unwrap() + 1;
    assert_near(caret(&view, next_row + COMMA + 1, cx).left(), below);
    // It paints nothing: no hint pill.
    let pills = view.read_with(cx, |view, _| {
        view.drawn_annotations().unwrap().inlay_hints.len()
    });
    assert_eq!(pills, 0);

    view.update(cx, |view, cx| {
        view.clear_virtual_padding();
        cx.notify();
    });
    park_then_draw(cx);
    assert_near(caret(&view, COMMA + 1, cx).left(), past);
}

#[gpui::test]
fn the_caret_steps_over_padding(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    pad(&view, vec![(COMMA, COLUMNS)], cx);
    let em = em(&view, cx);
    let left = caret(&view, COMMA, cx).left();
    let right = left + em * COLUMNS as f32;
    let outside = |caret: Bounds<Pixels>| caret.left() <= left || caret.left() >= right;

    view.update(cx, |view, _| view.model_mut().set_cursor(1));
    park_then_draw(cx);
    let mut visited = vec![head(&view, cx)];
    for _ in 0..2 {
        press("right", cx);
        visited.push(head(&view, cx));
    }
    for _ in 0..2 {
        press("left", cx);
        visited.push(head(&view, cx));
    }
    assert_eq!(visited, [1, COMMA, COMMA + 1, COMMA, 1]);
    for offset in [COMMA, COMMA + 1] {
        assert!(
            outside(caret(&view, offset, cx)),
            "caret at {offset} inside"
        );
    }
    // One step right from its offset crosses all of it and the comma.
    assert_near(caret(&view, COMMA + 1, cx).left(), right + em);
}

/// The left edges of the bar carets the last frame drew, in order.
fn drawn(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Pixels> {
    let mut lefts: Vec<Pixels> = view.read_with(cx, |view, _| {
        (view.drawn_bar_carets().iter())
            .map(|caret| caret.left())
            .collect()
    });
    lefts.sort_by(|a, b| a.partial_cmp(b).expect("a number"));
    lefts
}

/// The left and right edges of the padding at `offset`, before a comma.
fn edges(view: &Entity<EditorView>, offset: usize, cx: &mut VisualTestContext) -> (Pixels, Pixels) {
    let em = em(view, cx);
    let right = caret(view, offset + 1, cx).left() - em;
    (right - em * COLUMNS as f32, right)
}

#[gpui::test]
fn a_click_inside_padding_lands_at_its_nearer_edge(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let em = em(&view, cx);
    // Padding on both rows, a hint before the first row's.
    let second = TEXT.find('\n').unwrap() + 1 + COMMA;
    pad(&view, vec![(COMMA, COLUMNS), (second, COLUMNS)], cx);
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_inlay_hints(version, vec![hint(COMMA, "xx")]);
        cx.notify();
    });
    park_then_draw(cx);
    let (left, right) = edges(&view, COMMA, cx);
    // The padding's left edge is the hint's right.
    let hints = view.read_with(cx, |view, _| view.inlay_hint_bounds());
    let (_, hint) = hints.iter().find(|(at, _)| *at == COMMA).expect("drawn");
    assert_near(left, hint.right());
    let at = caret(&view, COMMA, cx);
    assert!(at.left() < hint.left() + px(0.5));
    let y = at.center().y;
    // Near its left edge, past the hint, and near its right edge, before
    // the comma: both its offset, never in the text either side, the caret
    // painted at the nearer edge.
    for (x, edge) in [(left + em * 0.3, left), (right - em * 0.3, right)] {
        view.update(cx, |view, _| view.model_mut().set_cursor(0));
        park_then_draw(cx);
        cx.simulate_click(point(x, y), Modifiers::none());
        park_then_draw(cx);
        assert_eq!(head(&view, cx), COMMA, "a click at {x:?}");
        let painted = view.read_with(cx, |view, _| view.presented_caret());
        assert_near(painted.expect("one caret").left(), edge);
    }
    // A caret alt-clicked near the second row's padding's right edge is
    // drawn there, and the first keeps its edge.
    let (_, second_right) = edges(&view, second, cx);
    let second_y = caret(&view, second, cx).center().y;
    cx.simulate_click(point(second_right - em * 0.3, second_y), Modifiers::alt());
    park_then_draw(cx);
    let heads = view.read_with(cx, |view, _| {
        (view.model().selections().iter())
            .map(|selection| selection.head())
            .collect::<Vec<_>>()
    });
    assert_eq!(heads, [COMMA, second]);
    let lefts = drawn(&view, cx);
    assert_eq!(lefts.len(), 2);
    assert_near(lefts[0], second_right.min(right));
    assert_near(lefts[1], second_right.max(right));
    // Moved off and back, with no frame between (as the palette runs
    // commands, in one dispatch): drawn at their offsets.
    cx.update(|window, cx| {
        for id in ["editor.move_right", "editor.move_left"] {
            let frame = fe_command::ContextFrame::new(fe_gpui::KEY_CONTEXT);
            let invocation = fe_command::Invocation::of(id)
                .expect("a command")
                .context(fe_command::ContextStack::new().with(frame));
            window.dispatch_action(Box::new(fe_gpui::commands::RunCommand(invocation)), cx);
        }
    });
    park_then_draw(cx);
    let at = [
        caret(&view, COMMA, cx).left(),
        caret(&view, second, cx).left(),
    ];
    let lefts = drawn(&view, cx);
    assert_eq!(lefts.len(), 2);
    assert_near(lefts[0], at[0].min(at[1]));
    assert_near(lefts[1], at[0].max(at[1]));
}

#[gpui::test]
fn a_composition_at_padding_draws_one_caret(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let em = em(&view, cx);
    pad(&view, vec![(COMMA, COLUMNS)], cx);
    let (_, right) = edges(&view, COMMA, cx);
    let y = caret(&view, COMMA, cx).center().y;
    cx.simulate_click(point(right - em * 0.3, y), Modifiers::none());
    park_then_draw(cx);
    assert_eq!(drawn(&view, cx), [right]);
    // Composing there, the composition's caret is the only one.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.replace_and_mark_text_in_range(None, "\u{306b}", None, window, cx)
        })
    });
    park_then_draw(cx);
    assert_eq!(drawn(&view, cx).len(), 1);
}

#[gpui::test]
fn a_copy_across_padding_copies_only_the_text(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    pad(&view, vec![(COMMA, COLUMNS)], cx);
    let row = TEXT.find('\n').unwrap();
    view.update(cx, |view, cx| view.select_and_reveal(0..row, cx));
    park_then_draw(cx);
    press("secondary-c", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(&TEXT[..row]));
    let text = view.read_with(cx, |view, _| view.model().text().to_string());
    assert_eq!(text, TEXT);
}

fn hint(offset: usize, label: &str) -> InlayHint {
    InlayHint {
        offset,
        label: label.into(),
        kind: None,
        padding_left: false,
        padding_right: false,
        data: None,
        tooltip: None,
        edits: Vec::new(),
    }
}

#[gpui::test]
fn inlay_hints_leave_padding_alone(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let em = em(&view, cx);
    let past = caret(&view, COMMA + 1, cx).left();
    pad(&view, vec![(COMMA, COLUMNS)], cx);
    // Hints set after it, one at its offset, leave it; the hint comes
    // first there.
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        view.set_inlay_hints(version, vec![hint(COMMA, "x"), hint(4, "y")]);
        cx.notify();
    });
    park_then_draw(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.virtual_padding()),
        [(COMMA, COLUMNS)]
    );
    let hints = view.read_with(cx, |view, _| view.inlay_hint_bounds());
    let (_, first) = hints.iter().find(|(at, _)| *at == COMMA).expect("drawn");
    let first = *first;
    assert_near(first.left(), caret(&view, COMMA, cx).left());
    let padded = caret(&view, COMMA + 1, cx).left() - em;
    assert_near(padded - first.right(), em * COLUMNS as f32);

    // Cleared, the hints go and the padding stays.
    view.update(cx, |view, cx| {
        view.clear_inlay_hints();
        cx.notify();
    });
    park_then_draw(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.virtual_padding()),
        [(COMMA, COLUMNS)]
    );
    assert_near(
        caret(&view, COMMA + 1, cx).left(),
        past + em * COLUMNS as f32,
    );
}

#[gpui::test]
fn padding_follows_an_edit_before_it(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx);
    let em = em(&view, cx);
    pad(&view, vec![(COMMA, COLUMNS), (TEXT.len() - 1, 1)], cx);
    view.update(cx, |view, cx| {
        let mut buffer = view.model_mut().buffer_mut();
        buffer.edit([(0..0, "xyz".to_string())], Origin::User);
        drop(buffer);
        cx.notify();
    });
    park_then_draw(cx);
    let moved = COMMA + 3;
    assert_eq!(
        view.read_with(cx, |view, _| view.virtual_padding()),
        [(moved, COLUMNS), (TEXT.len() + 2, 1)]
    );
    // Still before the comma, its columns wide.
    let gap = caret(&view, moved + 1, cx).left() - caret(&view, moved, cx).left();
    assert_near(gap, em * (COLUMNS + 1) as f32);

    // Deleting text strictly around it drops it.
    view.update(cx, |view, cx| {
        let mut buffer = view.model_mut().buffer_mut();
        buffer.edit([(moved - 1..moved + 1, String::new())], Origin::User);
        drop(buffer);
        cx.notify();
    });
    park_then_draw(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.virtual_padding()),
        [(TEXT.len(), 1)]
    );
}
