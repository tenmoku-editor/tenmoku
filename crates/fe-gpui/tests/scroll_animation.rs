//! A scroll a command or a jump makes glides over `motion.base` on kiln-ui's
//! tween: go to definition's `select_and_reveal`, find next, page down,
//! vim's `gg` and `zz`, however short, and through rows still being
//! wrapped. The wheel, typing and a paste move the view at once; with
//! reduced motion a jump lands on its next frame; a key, a command that
//! isn't a jump, a click or the wheel ends a glide where it's presented, or
//! one asked for before its first frame, and a second jump starts there.
//! A jump's caret stays in view while rows go on being wrapped after it
//! lands, gliding or not, until input moves the view.

use std::time::Duration;

use fe_buffer::Buffer;
use fe_config::{EditorPalette, themes};
use fe_editor::EditorModel;
use fe_gpui::MinimapOptions;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, init, set_vim_enabled};
use fe_ui::{MOTION_BASE, ease_out_cubic, set_motion};
use fe_vim::search::{FindQuery, Pattern};
use gpui::{
    App, ClipboardItem, Entity, Focusable as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollWheelEvent, TestAppContext,
    TouchPhase, VisualTestContext, Window, point, px, size,
};
use kiln_core::theme::ThemeData;

const ROWS: usize = 10_000;
const NEEDLE_ROW: usize = 7_000;

/// Ten thousand rows, each `row N`, but `needle` on [`NEEDLE_ROW`].
fn text() -> String {
    (0..ROWS)
        .map(|row| match row {
            NEEDLE_ROW => "needle\n".to_string(),
            row => format!("row {row}\n"),
        })
        .collect()
}

/// An editor on [`text`], focused and drawn, with vim as `vim` says.
fn editor(cx: &mut TestAppContext, vim: bool) -> (Entity<EditorView>, &mut VisualTestContext) {
    editor_on(text(), cx, vim)
}

/// An editor on `text`, focused and drawn, with vim as `vim` says.
fn editor_on(
    text: String,
    cx: &mut TestAppContext,
    vim: bool,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    cx.update(|cx| {
        init(cx);
        set_vim_enabled(cx, vim);
    });
    let theme = ThemeData::from_file(&themes::find("yohen").expect("Yohen ships").file());
    let (palette, _) = EditorPalette::for_theme(&theme);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(&text), None);
        let theme = EditorTheme::from_palette(&palette, &EditorSettings::default(), cx);
        EditorView::new(model, theme, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    draw(cx);
    (view, cx)
}

fn motion(on: bool, cx: &mut VisualTestContext) {
    cx.update(|_, cx| set_motion(on, cx));
    cx.run_until_parked();
}

/// Runs what's pending and draws, with the clock where it is.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// How far down the view is presented.
fn y(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    view.read_with(cx, |view, _| view.scroll_position().y.into())
}

/// Moves the clock on by `gap` and delivers the next frame: how many asked
/// for it, and where the view is presented after it.
fn frame(view: &Entity<EditorView>, gap: Duration, cx: &mut VisualTestContext) -> (usize, f32) {
    cx.executor().advance_clock(gap);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    (asked, y(view, cx))
}

/// Delivers frames 50 ms apart until none is asked for: where the view
/// ends up.
fn settle(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    // Rows still being wrapped ask for frames too, a slice each.
    for _ in 0..200 {
        if frame(view, Duration::from_millis(50), cx).0 == 0 {
            return y(view, cx);
        }
    }
    panic!("still asking for frames");
}

fn row_start(view: &Entity<EditorView>, row: usize, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.model().text().row_start(row as u32))
}

fn jump(view: &Entity<EditorView>, row: usize, cx: &mut VisualTestContext) {
    let at = row_start(view, row, cx);
    view.update(cx, |view, cx| view.select_and_reveal(at..at, cx));
    draw(cx);
}

/// Jumps with motion off: where the view lands today, in one frame.
fn jump_at_once(view: &Entity<EditorView>, row: usize, cx: &mut VisualTestContext) -> f32 {
    motion(false, cx);
    jump(view, row, cx);
    let landed = y(view, cx);
    motion(true, cx);
    landed
}

fn line_height(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    view.update(cx, |view, cx| view.scroll_to_buffer_line(10., cx));
    draw(cx);
    let line = y(view, cx) / 10.;
    view.update(cx, |view, cx| view.scroll_to_buffer_line(0., cx));
    draw(cx);
    line
}

/// The first and last rows the view shows.
fn shown_rows(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> (u32, u32) {
    let (top, rows) = view.read_with(cx, |view, _| view.viewport_rows()).unwrap();
    (top, top + rows - 1)
}

/// A point in the middle of the text.
fn middle(cx: &mut VisualTestContext) -> Point<Pixels> {
    let size = cx.update(|window, _| window.viewport_size());
    point(size.width / 2., size.height / 2.)
}

fn wheel(lines: f32, cx: &mut VisualTestContext) {
    let position = middle(cx);
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Lines(point(0., -lines)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    cx.run_until_parked();
}

/// Asserts that `at` is strictly between `start` and `end`.
fn between(at: f32, start: f32, end: f32) {
    let (low, high) = (start.min(end), start.max(end));
    assert!(low < at && at < high, "{at} not between {start} and {end}");
}

/// Asserts that a key's or a call's view is presented at `start` on its own
/// frame, partway after the next and at its end, somewhere else, once
/// settled.
fn glides(view: &Entity<EditorView>, start: f32, cx: &mut VisualTestContext) {
    assert_eq!(y(view, cx), start, "the first frame is where it was");
    let (asked, first) = frame(view, Duration::from_millis(30), cx);
    assert!(asked > 0);
    let end = settle(view, cx);
    between(first, start, end);
}

#[gpui::test]
fn a_jump_glides_along_ease_out_cubic_over_motion_base(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let target = jump_at_once(&view, 5_000, cx);
    assert!(target > 1_000., "{target}");
    motion(false, cx);
    jump(&view, 0, cx);
    motion(true, cx);
    let start = y(&view, cx);
    assert_eq!(start, 0.);

    jump(&view, 5_000, cx);
    let expected = |ms: u64| {
        let t = ms as f32 / MOTION_BASE.as_millis() as f32;
        start + (target - start) * ease_out_cubic(t)
    };
    assert_eq!(y(&view, cx), expected(0));
    for ms in [50, 100] {
        let (asked, at) = frame(&view, Duration::from_millis(50), cx);
        assert!(asked > 0, "{ms} ms");
        assert!(
            (at - expected(ms)).abs() <= 1.,
            "{ms} ms: {at} vs {}",
            expected(ms)
        );
    }
    let (asked, at) = frame(&view, Duration::from_millis(50), cx);
    assert!(asked > 0, "150 ms");
    assert_eq!(at, target);
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, target));
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(5_000)) == Some(true));
}

#[gpui::test]
fn page_down_glides(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    // The caret on the last row shown: a page down scrolls a page.
    let (_, bottom) = shown_rows(&view, cx);
    let start = jump_at_once(&view, bottom as usize, cx);
    cx.simulate_keystrokes("pagedown");
    cx.run_until_parked();
    glides(&view, start, cx);
    let (top, _) = shown_rows(&view, cx);
    assert!(top > bottom / 2, "{top}");
}

#[gpui::test]
fn find_next_to_an_offscreen_match_glides(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    motion(true, cx);
    let pattern = Pattern::from_query(&FindQuery {
        text: "needle".into(),
        match_case: true,
        ..FindQuery::default()
    })
    .unwrap();
    view.update(cx, |view, cx| view.set_find(Some(pattern), cx));
    draw(cx);
    assert!(view.update(cx, |view, cx| view.find_next(cx)));
    cx.run_until_parked();
    glides(&view, 0., cx);
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(NEEDLE_ROW as u32)) == Some(true));
}

#[gpui::test]
fn vim_gg_glides(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, true);
    let start = jump_at_once(&view, 5_000, cx);
    cx.simulate_keystrokes("g g");
    cx.run_until_parked();
    glides(&view, start, cx);
    assert_eq!(y(&view, cx), 0.);
}

#[gpui::test]
fn vim_zz_glides(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, true);
    let (_, bottom) = shown_rows(&view, cx);
    assert!(bottom > 10, "{bottom} rows");
    // The caret near the bottom: `zz` brings it to the middle.
    let start = jump_at_once(&view, bottom as usize - 2, cx);
    cx.simulate_keystrokes("z z");
    cx.run_until_parked();
    glides(&view, start, cx);
}

#[gpui::test]
fn the_wheel_scrolls_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    motion(true, cx);
    let line = line_height(&view, cx);
    wheel(10., cx);
    draw(cx);
    let at = y(&view, cx);
    assert!((at - 10. * line).abs() < 1., "{at}");
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, at));
}

#[gpui::test]
fn typing_at_an_offscreen_caret_scrolls_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    jump_at_once(&view, 5_000, cx);
    wheel(-100_000., cx);
    draw(cx);
    assert_eq!(y(&view, cx), 0.);
    cx.simulate_input("x");
    draw(cx);
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(5_000)) == Some(true));
    let at = y(&view, cx);
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, at));
}

#[gpui::test]
fn enter_on_the_last_row_shown_scrolls_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let (_, bottom) = shown_rows(&view, cx);
    jump_at_once(&view, bottom as usize, cx);
    let before = y(&view, cx);
    // The caret glides to the row's end (`editor.smooth_caret`) first.
    cx.simulate_keystrokes("end");
    settle(&view, cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    let at = y(&view, cx);
    assert!(at > before, "{before} to {at}");
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(bottom + 1)) == Some(true));
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, at));
}

#[gpui::test]
fn pasting_a_hundred_rows_scrolls_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let (_, bottom) = shown_rows(&view, cx);
    jump_at_once(&view, bottom as usize, cx);
    let pasted: String = (0..100).map(|i| format!("pasted {i}\n")).collect();
    cx.write_to_clipboard(ClipboardItem::new_string(pasted));
    cx.simulate_keystrokes("cmd-v");
    draw(cx);
    let at = y(&view, cx);
    assert!(at > 0., "{at}");
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(bottom + 100)) == Some(true));
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, at));
}

#[gpui::test]
fn with_reduced_motion_a_jump_lands_on_its_next_frame(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let target = jump_at_once(&view, 5_000, cx);
    motion(false, cx);
    jump(&view, 0, cx);
    motion(true, cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    jump(&view, 5_000, cx);
    assert_eq!(y(&view, cx), target);
    assert_eq!(frame(&view, Duration::ZERO, cx), (0, target));
}

/// Asserts that the view stays at `at` from here on: the frame the glide
/// asked for before it ended draws it there, and asks for no more.
fn stays(view: &Entity<EditorView>, at: f32, cx: &mut VisualTestContext) {
    assert_eq!(frame(view, Duration::from_millis(50), cx).1, at);
    assert_eq!(frame(view, Duration::from_millis(50), cx), (0, at));
}

/// Jumps to row 5000 from the top and delivers a frame 50 ms on: where the
/// glide is presented.
fn partway(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> f32 {
    motion(true, cx);
    jump(view, 5_000, cx);
    let (asked, at) = frame(view, Duration::from_millis(50), cx);
    assert!(asked > 0 && at > 0.);
    at
}

#[gpui::test]
fn a_key_ends_a_glide_where_it_is(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let at = partway(&view, cx);
    // Bound to nothing: it only ends the glide.
    cx.simulate_keystrokes("f19");
    draw(cx);
    assert_eq!(y(&view, cx), at);
    stays(&view, at, cx);
}

#[gpui::test]
fn a_click_ends_a_glide_where_it_is(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let at = partway(&view, cx);
    let position = middle(cx);
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    draw(cx);
    assert_eq!(y(&view, cx), at);
    stays(&view, at, cx);
}

#[gpui::test]
fn the_wheel_ends_a_glide_and_scrolls_from_where_it_is(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let line = line_height(&view, cx);
    let at = partway(&view, cx);
    wheel(3., cx);
    draw(cx);
    let scrolled = y(&view, cx);
    assert!(
        (scrolled - (at + 3. * line)).abs() < 1.,
        "{at} to {scrolled}"
    );
    stays(&view, scrolled, cx);
}

#[gpui::test]
fn a_second_jump_glides_from_where_the_first_is(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let at = partway(&view, cx);
    jump(&view, 8_000, cx);
    glides(&view, at, cx);
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(8_000)) == Some(true));
}

#[gpui::test]
fn a_scroll_of_less_than_a_row_glides(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, true);
    let line = line_height(&view, cx);
    motion(true, cx);
    // The caret a row down, then the view half a row down: `zt` then
    // scrolls half a row.
    cx.simulate_keystrokes("j");
    draw(cx);
    let position = middle(cx);
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(-line / 2.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    draw(cx);
    let start = y(&view, cx);
    assert_eq!(start, line / 2.);
    cx.simulate_keystrokes("z t");
    cx.run_until_parked();
    glides(&view, start, cx);
    let end = y(&view, cx);
    assert!((end - start).abs() <= line, "{start} to {end}");
}

#[gpui::test]
fn a_cursor_key_ends_a_glide_and_reveals_the_caret_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    partway(&view, cx);
    cx.simulate_keystrokes("down");
    draw(cx);
    // At once, not gliding again from where it was.
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(5_001)) == Some(true));
    let at = y(&view, cx);
    stays(&view, at, cx);
}

#[gpui::test]
fn a_bound_key_that_scrolls_nothing_ends_a_glide_where_it_is(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, true);
    let at = partway(&view, cx);
    // Vim's `m` sets a mark: the caret and the view stay.
    cx.simulate_keystrokes("m a");
    draw(cx);
    assert_eq!(y(&view, cx), at);
    stays(&view, at, cx);
}

/// Jumps to row 5000 from the top, then does `then` before any frame.
fn jump_then(
    view: &Entity<EditorView>,
    cx: &mut VisualTestContext,
    then: impl FnOnce(&mut Window, &mut App),
) {
    let at = row_start(view, 5_000, cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.select_and_reveal(at..at, cx));
        then(window, cx);
    });
    draw(cx);
}

fn press_at(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 1,
        }),
        cx,
    );
}

#[gpui::test]
fn a_click_before_a_jumps_first_frame_keeps_the_view(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    motion(true, cx);
    let position = middle(cx);
    jump_then(&view, cx, |window, cx| press_at(position, window, cx));
    // The click put the caret where it was, in view.
    assert_eq!(y(&view, cx), 0.);
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, 0.));
}

#[gpui::test]
fn the_wheel_before_a_jumps_first_frame_scrolls_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    let line = line_height(&view, cx);
    motion(true, cx);
    let position = middle(cx);
    jump_then(&view, cx, |window, cx| {
        let wheel = ScrollWheelEvent {
            position,
            delta: ScrollDelta::Lines(point(0., -3.)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
        };
        window.dispatch_event(PlatformInput::ScrollWheel(wheel), cx);
    });
    let at = y(&view, cx);
    assert!((at - 3. * line).abs() < 1., "{at}");
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, at));
}

#[gpui::test]
fn a_minimap_press_before_a_jumps_first_frame_scrolls_at_once(cx: &mut TestAppContext) {
    let (view, cx) = editor(cx, false);
    view.update(cx, |view, cx| {
        view.set_minimap(Some(MinimapOptions::default()), cx)
    });
    draw(cx);
    motion(true, cx);
    let bounds = view
        .read_with(cx, |view, _| view.minimap_bounds())
        .expect("a minimap");
    // Low on the minimap: the rows there come to the middle of the view.
    let position = point(
        bounds.origin.x + bounds.size.width / 2.,
        bounds.origin.y + bounds.size.height * 0.9,
    );
    jump_then(&view, cx, |window, cx| press_at(position, window, cx));
    let at = y(&view, cx);
    assert!(at > 0., "{at}");
    assert_eq!(frame(&view, Duration::from_millis(50), cx), (0, at));
}

/// 1.6 MB of long rows, which wrap a dozen slices at a time.
fn long_rows() -> String {
    (0..4_000)
        .map(|row| format!("{row:05} {}\n", "word ".repeat(80)))
        .collect()
}

/// Soft wraps the view's rows, every one of them, then narrows the window
/// so they're wrapped again a slice a frame.
fn wrap_then_narrow(view: &Entity<EditorView>, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("alt-z");
    settle(view, cx);
    let pending = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| view.model().display().wrap_is_pending())
    };
    assert!(!pending(cx));
    cx.simulate_resize(size(px(700.), px(500.)));
    draw(cx);
    assert!(pending(cx));
}

fn wrapping(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| view.model().display().wrap_is_pending())
}

#[gpui::test]
fn a_jump_while_rows_wrap_glides_to_the_caret(cx: &mut TestAppContext) {
    let (view, cx) = editor_on(long_rows(), cx, false);
    motion(true, cx);
    wrap_then_narrow(&view, cx);
    let start = y(&view, cx);
    jump(&view, 3_000, cx);
    assert!(wrapping(&view, cx));
    glides(&view, start, cx);
    assert!(!wrapping(&view, cx));
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(3_000)) == Some(true));
}

#[gpui::test]
fn rows_wrapping_mid_glide_still_bring_the_caret_into_view(cx: &mut TestAppContext) {
    let (view, cx) = editor_on(long_rows(), cx, false);
    motion(true, cx);
    cx.simulate_keystrokes("alt-z");
    settle(&view, cx);
    jump(&view, 3_000, cx);
    let (asked, at) = frame(&view, Duration::from_millis(50), cx);
    assert!(asked > 0 && at > 0.);
    cx.simulate_resize(size(px(700.), px(500.)));
    cx.run_until_parked();
    assert!(wrapping(&view, cx));
    settle(&view, cx);
    assert!(!wrapping(&view, cx));
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(3_000)) == Some(true));
}

// A jump's caret, revealed, stays in view while rows go on being wrapped
// after it lands: a later slice that wraps rows above it again keeps the
// top where it is, and would take it out of view. Input ends that.

/// Delivers frames 50 ms apart until none is asked for, asserting that
/// each shows buffer row `row`.
fn keeps_showing(view: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) {
    for at in 1..200 {
        let (asked, _) = frame(view, Duration::from_millis(50), cx);
        let shown = view.read_with(cx, |view, _| view.shows_buffer_row(row));
        assert!(shown == Some(true), "frame {at}: row {row} out of view");
        if asked == 0 {
            assert!(!wrapping(view, cx));
            return;
        }
    }
    panic!("still asking for frames");
}

#[gpui::test]
fn rows_wrapping_after_a_jumps_glide_keep_the_caret_in_view(cx: &mut TestAppContext) {
    let (view, cx) = editor_on(long_rows(), cx, false);
    motion(true, cx);
    wrap_then_narrow(&view, cx);
    jump(&view, 3_000, cx);
    // The glide, over motion.base, ends with rows still to wrap.
    for _ in 0..4 {
        frame(&view, Duration::from_millis(50), cx);
    }
    assert!(wrapping(&view, cx));
    keeps_showing(&view, 3_000, cx);
}

#[gpui::test]
fn with_reduced_motion_rows_wrapping_after_a_jump_keep_the_caret_in_view(cx: &mut TestAppContext) {
    let (view, cx) = editor_on(long_rows(), cx, false);
    motion(true, cx);
    wrap_then_narrow(&view, cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    jump(&view, 3_000, cx);
    assert!(wrapping(&view, cx));
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(3_000)) == Some(true));
    keeps_showing(&view, 3_000, cx);
}

#[gpui::test]
fn the_wheel_after_a_jump_while_rows_wrap_leaves_the_caret_out_of_view(cx: &mut TestAppContext) {
    let (view, cx) = editor_on(long_rows(), cx, false);
    motion(true, cx);
    wrap_then_narrow(&view, cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    jump(&view, 3_000, cx);
    wheel(-200., cx);
    assert!(wrapping(&view, cx));
    settle(&view, cx);
    assert!(!wrapping(&view, cx));
    assert!(view.read_with(cx, |view, _| view.shows_buffer_row(3_000)) == Some(false));
}
