//! What the tests of a GPUI window do over and over: draw a frame, press
//! keys, type text, and on Unix write an executable script for a fake tool.
//!
//! A dev-dependency only. It needs nothing but `gpui`'s `VisualTestContext`,
//! so any fe-* crate can use it without a cycle. kiln's crates keep
//! `kiln::testing`, since kiln must not depend on an fe-* crate.

use gpui::VisualTestContext;

mod script;

#[cfg(unix)]
pub use script::executable_script;

/// Runs until parked, draws a frame, and runs until parked again, so that
/// what was pending is in the frame and what the frame started has run.
pub fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    draw_frame(cx);
    cx.run_until_parked();
}

/// Draws a frame and nothing else: tasks pending before it don't run first,
/// and those it starts don't run after it.
pub fn draw_frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// [`draw`], with the window refreshed first, so that every view renders
/// afresh, cached ones too.
pub fn draw_refreshed(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

/// Runs until parked, then draws a frame, leaving what the frame started
/// pending.
pub fn park_then_draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    draw_frame(cx);
}

/// Draws a frame, then runs until parked, without running what was pending
/// before the frame first.
pub fn draw_then_park(cx: &mut VisualTestContext) {
    draw_frame(cx);
    cx.run_until_parked();
}

/// Presses `keys`, space-separated keystrokes such as `"cmd-shift-p down"`,
/// on what has focus, then [`draw`]s.
pub fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    draw(cx);
}

/// Types `text` a character at a time on what has focus, then [`draw`]s.
pub fn type_text(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(text);
    draw(cx);
}
