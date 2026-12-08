//! A lone caret glides to where it moves over `motion.fast` on kiln-ui's
//! tween (`editor.smooth_caret`, on by default), for a move up to a screen
//! away. Typing, a click, an edit by any command and a further move put it
//! there at once, as do several carets, a selection, the setting off and
//! reduced motion; a move partway through a glide starts the next one from
//! where the caret is presented.

use std::time::Duration;

use fe_buffer::Buffer;
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_config::{EditorPalette, themes};
use fe_editor::EditorModel;
use fe_gpui::{
    EditorSettings, EditorTheme, EditorView, commands::RunCommand, init, set_vim_enabled,
};
use fe_ui::{MOTION_FAST, ease_out_cubic, set_motion};
use gpui::{
    Bounds, Entity, Focusable as _, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, point, px,
};
use kiln_core::theme::ThemeData;

const ROWS: usize = 200;

/// Two hundred rows, each `row N`, but row 1, which runs on several
/// screens wide.
fn text() -> String {
    (0..ROWS)
        .map(|row| match row {
            1 => format!("row 1 {}\n", "long ".repeat(2_000)),
            row => format!("row {row}\n"),
        })
        .collect()
}

/// An editor on [`text`], focused and drawn, with motion on.
fn editor(cx: &mut TestAppContext, vim: bool) -> (Entity<EditorView>, &mut VisualTestContext) {
    cx.update(|cx| {
        init(cx);
        set_vim_enabled(cx, vim);
    });
    let theme = ThemeData::from_file(&themes::find("yohen").expect("Yohen ships").file());
    let (palette, _) = EditorPalette::for_theme(&theme);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(&text()), None);
        let theme = EditorTheme::from_palette(&palette, &EditorSettings::default(), cx);
        EditorView::new(model, theme, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
        set_motion(true, cx);
    });
    draw(cx);
    (view, cx)
}

/// Runs what's pending and draws, with the clock where it is.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Moves the clock on by `gap` and delivers the next frame: how many asked
/// for it.
fn frame(gap: Duration, cx: &mut VisualTestContext) -> usize {
    cx.executor().advance_clock(gap);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    asked
}

/// The lone caret as the last frame painted it.
fn caret(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    view.read_with(cx, |view, _| view.presented_caret())
        .expect("a lone caret painted")
}

/// Where the last frame laid out the primary caret: where it lands.
fn target(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    view.update(cx, |view, _| {
        let head = view.model().primary_selection().head();
        view.caret_bounds_at(head)
    })
    .expect("the caret's row laid out")
}

/// Runs the command `id` in the editor, as its key would, and draws.
fn command(id: &str, cx: &mut VisualTestContext) {
    let frame = ContextFrame::new(fe_gpui::KEY_CONTEXT);
    let invocation = Invocation::of(id).unwrap();
    let command = RunCommand(invocation.context(ContextStack::new().with(frame)));
    cx.update(|window, cx| window.dispatch_action(Box::new(command), cx));
    draw(cx);
}

fn row_start(view: &Entity<EditorView>, row: usize, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.model().text().row_start(row as u32))
}

/// Moves the caret to the start of `row`, as go to line does, and draws.
fn move_to(view: &Entity<EditorView>, row: usize, cx: &mut VisualTestContext) {
    let at = row_start(view, row, cx);
    view.update(cx, |view, cx| view.select_and_reveal(at..at, cx));
    draw(cx);
}

/// `from` moved `t` of the way, eased, to `to`.
fn along(from: Bounds<Pixels>, to: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let eased = ease_out_cubic(t);
    let mix = |a: Pixels, b: Pixels| a + (b - a) * eased;
    Bounds {
        origin: point(
            mix(from.origin.x, to.origin.x),
            mix(from.origin.y, to.origin.y),
        ),
        size: gpui::size(
            mix(from.size.width, to.size.width),
            mix(from.size.height, to.size.height),
        ),
    }
}

/// Asserts that `at` is within a pixel of `expected`, edge by edge.
fn near(at: Bounds<Pixels>, expected: Bounds<Pixels>, what: &str) {
    let close = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.);
    assert!(
        close(at.origin.x, expected.origin.x)
            && close(at.origin.y, expected.origin.y)
            && close(at.size.width, expected.size.width)
            && close(at.size.height, expected.size.height),
        "{what}: {at:?} vs {expected:?}"
    );
}

/// Asserts that the last frame painted the caret where it lands, and that
/// no frame is asked for after it.
fn landed(view: &Entity<EditorView>, cx: &mut VisualTestContext, what: &str) {
    assert_eq!(caret(view, cx), target(view, cx), "{what}");
    assert_eq!(
        frame(Duration::from_millis(16), cx),
        0,
        "{what}: frames asked"
    );
}

/// Where the caret lands at the start of `row`, found with motion off and
/// put back.
fn landing(view: &Entity<EditorView>, row: usize, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let back = view.read_with(cx, |view, _| view.model().primary_selection().head());
    cx.update(|_, cx| set_motion(false, cx));
    move_to(view, row, cx);
    let landed = caret(view, cx);
    view.update(cx, |view, cx| view.select_and_reveal(back..back, cx));
    draw(cx);
    cx.update(|_, cx| set_motion(true, cx));
    draw(cx);
    landed
}

#[gpui::test]
fn moving_the_caret_ten_rows_down_glides_along_ease_out_cubic_over_motion_fast(
    cx: &mut TestAppContext,
) {
    let (view, cx) = editor(cx, false);
    let start = caret(&view, cx);
    let end = landing(&view, 10, cx);
    assert!(end.origin.y > start.origin.y + px(100.), "{end:?}");
    assert_eq!(caret(&view, cx), start);

    move_to(&view, 10, cx);
    assert_eq!(MOTION_FAST, Duration::from_millis(80));
    near(caret(&view, cx), along(start, end, 0.), "0 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0, "40 ms asked");
    near(caret(&view, cx), along(start, end, 0.5), "40 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0, "80 ms asked");
    assert_eq!(caret(&view, cx), end, "80 ms");
    // Done: nothing more is asked for, and it stays.
    assert_eq!(frame(Duration::from_millis(40), cx), 0);
    assert_eq!(caret(&view, cx), end);
    assert_eq!(frame(Duration::from_millis(40), cx), 0);
}

#[gpui::test]
fn an_arrow_key_glides_one_row(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let start = caret(&view, cx);
    cx.simulate_keystrokes("down");
    draw(cx);
    let end = target(&view, cx);
    assert!(end.origin.y > start.origin.y);
    near(caret(&view, cx), start, "0 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    near(caret(&view, cx), along(start, end, 0.5), "40 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    landed(&view, cx, "80 ms");
}

#[gpui::test]
fn a_vim_motion_glides_the_block(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, true);
    let start = caret(&view, cx);
    cx.simulate_keystrokes("1 0 j");
    draw(cx);
    let end = target(&view, cx);
    assert!(end.origin.y > start.origin.y + px(100.));
    let top = |cx: &mut VisualTestContext| caret(&view, cx).origin.y;
    assert!((top(cx) - start.origin.y).abs() <= px(1.), "0 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    let along_y = along(start, end, 0.5).origin.y;
    assert!((top(cx) - along_y).abs() <= px(1.), "40 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    assert_eq!(caret(&view, cx).origin, end.origin);
    assert_eq!(frame(Duration::from_millis(40), cx), 0);
}

#[gpui::test]
fn typing_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let before = caret(&view, cx);
    cx.simulate_input("x");
    draw(cx);
    assert!(caret(&view, cx).origin.x > before.origin.x);
    landed(&view, cx, "typed");
    // A new row too.
    cx.simulate_keystrokes("enter");
    draw(cx);
    landed(&view, cx, "a new row");
}

#[gpui::test]
fn a_click_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let end = landing(&view, 8, cx);
    let position = end.center();
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    draw(cx);
    let head = view.read_with(cx, |view, _| view.model().primary_selection().head());
    assert_eq!(head, row_start(&view, 8, cx));
    landed(&view, cx, "clicked");
}

#[gpui::test]
fn an_edit_by_a_command_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    move_to(&view, 10, cx);
    frame(MOTION_FAST, cx);
    cx.simulate_input("x");
    draw(cx);
    move_to(&view, 0, cx);
    frame(MOTION_FAST, cx);
    frame(MOTION_FAST, cx);
    // Undo takes the caret back to row 10, with the edit.
    command("editor.undo", cx);
    let head = view.read_with(cx, |view, _| view.model().primary_selection().head());
    assert_eq!(head, row_start(&view, 10, cx));
    landed(&view, cx, "undone");
}

#[gpui::test]
fn a_move_further_than_the_visible_rows_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let (_, rows) = view.read_with(cx, |view, _| view.viewport_rows()).unwrap();
    assert!((rows as usize) < ROWS / 2, "{rows}");
    let row = rows as usize + 5;
    move_to(&view, row, cx);
    // The view glides down to it, the caret with its text: where it's on
    // screen, it's where it lands.
    let on_screen = |view: &Entity<EditorView>, cx: &mut VisualTestContext| {
        let painted = view.read_with(cx, |view, _| view.presented_caret());
        if let Some(painted) = painted {
            assert_eq!(painted, target(view, cx));
        }
        painted.is_some()
    };
    on_screen(&view, cx);
    for _ in 0..20 {
        let asked = frame(Duration::from_millis(30), cx);
        let shown = on_screen(&view, cx);
        if asked == 0 {
            assert!(shown);
            return;
        }
    }
    panic!("still asking for frames");
}

#[gpui::test]
fn several_carets_or_a_selection_never_glide(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    // A selection: no lone caret, and nothing asked for.
    cx.simulate_keystrokes("shift-down shift-down");
    draw(cx);
    assert_eq!(view.read_with(cx, |view, _| view.presented_caret()), None);
    assert_eq!(frame(Duration::from_millis(16), cx), 0);
    // Collapsed to a lone caret again, it's there at once.
    cx.simulate_keystrokes("right");
    draw(cx);
    landed(&view, cx, "after a selection");

    command("editor.add_cursor_below", cx);
    let carets = view.read_with(cx, |view, _| view.model().selections().len());
    assert_eq!(carets, 2);
    assert_eq!(view.read_with(cx, |view, _| view.presented_caret()), None);
    cx.simulate_keystrokes("down down");
    draw(cx);
    assert_eq!(frame(Duration::from_millis(16), cx), 0);
    cx.simulate_keystrokes("escape");
    draw(cx);
    let carets = view.read_with(cx, |view, _| view.model().selections().len());
    assert_eq!(carets, 1);
    landed(&view, cx, "after several carets");
}

#[gpui::test]
fn with_smooth_caret_off_a_move_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let settings = EditorSettings {
        smooth_caret: false,
        ..EditorSettings::default()
    };
    view.update(cx, |view, cx| view.apply_settings(&settings, cx));
    draw(cx);
    move_to(&view, 10, cx);
    landed(&view, cx, "off");
    cx.simulate_keystrokes("up");
    draw(cx);
    landed(&view, cx, "off, a key");

    // Back on, it glides again.
    view.update(cx, |view, cx| {
        view.apply_settings(&EditorSettings::default(), cx)
    });
    draw(cx);
    let start = caret(&view, cx);
    move_to(&view, 0, cx);
    assert_eq!(caret(&view, cx), start);
    assert!(frame(Duration::from_millis(40), cx) > 0);
}

#[gpui::test]
fn with_reduced_motion_a_move_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw(cx);
    move_to(&view, 10, cx);
    landed(&view, cx, "reduced");
    cx.simulate_keystrokes("up");
    draw(cx);
    landed(&view, cx, "reduced, a key");
}

#[gpui::test]
fn a_move_during_a_glide_starts_from_where_the_caret_is_presented(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let end = landing(&view, 20, cx);
    move_to(&view, 10, cx);
    assert!(frame(Duration::from_millis(40), cx) > 0);
    let partway = caret(&view, cx);
    assert!(partway.origin.y < end.origin.y);
    move_to(&view, 20, cx);
    near(caret(&view, cx), partway, "0 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    near(caret(&view, cx), along(partway, end, 0.5), "40 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    assert_eq!(caret(&view, cx), end);
    assert_eq!(frame(Duration::from_millis(40), cx), 0);
}

/// Where the last frame painted the caret in the text's coordinates: its
/// window position, scrolled back.
fn in_text(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (f32, f32) {
    let painted = caret(view, cx);
    let scroll = view.read_with(cx, |view, _| view.scroll_position());
    (
        f32::from(painted.origin.x + scroll.x),
        f32::from(painted.origin.y + scroll.y),
    )
}

#[gpui::test]
fn a_move_across_within_the_text_area_glides(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    move_to(&view, 3, cx);
    frame(MOTION_FAST, cx);
    frame(MOTION_FAST, cx);
    let start = caret(&view, cx);
    cx.simulate_keystrokes("end");
    draw(cx);
    let end = target(&view, cx);
    assert!(end.origin.x > start.origin.x);
    near(caret(&view, cx), start, "0 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    near(caret(&view, cx), along(start, end, 0.5), "40 ms");
    assert!(frame(Duration::from_millis(40), cx) > 0);
    landed(&view, cx, "80 ms");
}

#[gpui::test]
fn a_move_across_further_than_the_text_area_lands_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    move_to(&view, 1, cx);
    frame(MOTION_FAST, cx);
    frame(MOTION_FAST, cx);
    let before = view.read_with(cx, |view, _| view.scroll_position().x);
    // The row's end is screens away across: the view scrolls to it, and
    // the caret is there at once, in view.
    cx.simulate_keystrokes("end");
    draw(cx);
    let scrolled = view.read_with(cx, |view, _| view.scroll_position().x);
    let width = cx.update(|window, _| window.viewport_size().width);
    assert!(scrolled - before > width * 2., "{before:?} to {scrolled:?}");
    let caret = caret(&view, cx);
    assert!(
        caret.origin.x >= px(0.) && caret.right() <= width,
        "{caret:?}"
    );
    landed(&view, cx, "the row's end");
    // And back to its start, the same.
    cx.simulate_keystrokes("home");
    draw(cx);
    landed(&view, cx, "the row's start");
}

#[gpui::test]
fn moves_each_within_a_screen_glide_however_far_they_add_up(cx: &mut TestAppContext) {
    // Vim's counted `j`, which scrolls at once, the caret in view.
    let (view, cx) = editor(cx, true);
    let (_, rows) = view.read_with(cx, |view, _| view.viewport_rows()).unwrap();
    let rows = rows as usize;
    assert!(rows >= 12, "{rows}");
    let (first, second) = (rows - 5, 2 * rows - 7);
    let keys = |count: usize| {
        let digits: Vec<String> = count.to_string().chars().map(String::from).collect();
        format!("{} j", digits.join(" "))
    };
    cx.simulate_keystrokes(&keys(first));
    draw(cx);
    let line = f32::from(target(&view, cx).origin.y - caret(&view, cx).origin.y) / first as f32;
    // On its first frame, the glide is still at row 0 ...
    let presented = in_text(&view, cx);
    // ... and the next move, within a screen of where the first lands but
    // further from where the caret is painted, glides from there.
    assert!(second - first <= rows);
    assert!((second as f32 * line - presented.1) / line > rows as f32);
    cx.simulate_keystrokes(&keys(second - first));
    draw(cx);
    let head = view.read_with(cx, |view, _| view.model().primary_selection().head());
    assert_eq!(head, row_start(&view, second, cx));
    assert!(view.read_with(cx, |view, _| view.scroll_position().y) > px(0.));
    let (x, y) = in_text(&view, cx);
    assert!(
        (x - presented.0).abs() <= 1. && (y - presented.1).abs() <= 1.,
        "0 ms: {:?} vs {presented:?}",
        (x, y)
    );
    assert!(frame(Duration::from_millis(40), cx) > 0);
    let (_, partway) = in_text(&view, cx);
    let scroll = f32::from(view.read_with(cx, |view, _| view.scroll_position().y));
    let target_y = f32::from(target(&view, cx).origin.y) + scroll;
    let expected = presented.1 + (target_y - presented.1) * ease_out_cubic(0.5);
    assert!(
        (partway - expected).abs() <= 1.,
        "40 ms: {partway} vs {expected}"
    );
    assert!(frame(Duration::from_millis(40), cx) > 0);
    // The block lands on the bar's place, a glyph wide.
    assert_eq!(caret(&view, cx).origin, target(&view, cx).origin, "80 ms");
    assert_eq!(frame(Duration::from_millis(40), cx), 0);
}
