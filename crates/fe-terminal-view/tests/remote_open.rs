//! A remote view's session opens off the UI thread (D § 11), and what's
//! typed, pasted or composed before it lands reaches the pty in order once
//! it does; an open that fails drops it (T2063 review round 1, F3).
//!
//! The view's host is this machine's pty, marked remote so it opens as a
//! remote one does: on the background executor, which in a GPUI test runs
//! only when the test lets it. Keys dispatched without running it arrive
//! while the open is in flight.

#![cfg(unix)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use fe_terminal_view::{LocalPty, TerminalOptions, TerminalStyle, TerminalView, TerminalViewEvent};
use gpui::{
    AppContext as _, ClipboardItem, Entity, EntityInputHandler as _, Focusable as _, Hsla,
    IntoElement, Keystroke, ParentElement as _, Styled as _, TestAppContext, VisualTestContext,
    div, px, rgb,
};

/// The platform's paste key.
#[cfg(target_os = "macos")]
const PASTE: &str = "cmd-v";
#[cfg(not(target_os = "macos"))]
const PASTE: &str = "ctrl-shift-v";

fn style() -> TerminalStyle {
    let background: Hsla = rgb(0x101010).into();
    TerminalStyle {
        font_family: "Menlo".into(),
        font_fallbacks: Vec::new(),
        font_size: px(14.),
        line_height: TerminalStyle::LINE_HEIGHT,
        background,
        foreground: rgb(0xd0d0d0).into(),
        cursor: rgb(0xffcc00).into(),
        selection: rgb(0x334466).into(),
        ansi: TerminalStyle::ansi_for(background),
    }
}

/// Draws until `done` holds. Panics after 5 s, naming `what`.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// The window's root: empty until the test puts the view in, so the
/// view's first layout, and the open it starts, are the test's own.
struct Holder(Option<Entity<TerminalView>>);

impl gpui::Render for Holder {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

/// A focused view on a remote-marked host running `options`, laid out
/// once: its open is queued, not run. Also the events it emits.
fn opening(
    cx: &mut TestAppContext,
    options: TerminalOptions,
) -> (
    Entity<TerminalView>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<TerminalViewEvent>>>,
) {
    // The pty's threads wake the view's event task.
    cx.executor().allow_parking();
    let (holder, cx) = cx.add_window_view(|_, _| Holder(None));
    let events = Rc::new(RefCell::new(Vec::new()));
    let view = cx.update(|window, cx| {
        let view = cx.new(|cx| {
            TerminalView::new_on(options, style(), Arc::new(LocalPty), true, window, cx).unwrap()
        });
        let heard = events.clone();
        cx.subscribe(&view, move |_, event: &TerminalViewEvent, _| {
            heard.borrow_mut().push(event.clone());
        })
        .detach();
        holder.update(cx, |holder, cx| {
            holder.0 = Some(view.clone());
            cx.notify();
        });
        window.focus(&view.focus_handle(cx), cx);
        window.draw(cx).clear(cx);
        view
    });
    assert!(
        view.read_with(cx, |view, _| view.grid_size().is_some()),
        "the view was laid out"
    );
    assert!(
        view.read_with(cx, |view, _| view.terminal().is_none()),
        "the open is in flight"
    );
    (view, cx, events)
}

/// Dispatches `keys` without running the executor, so an open in flight
/// stays so.
fn press(keys: &str, cx: &mut VisualTestContext) {
    for key in keys.split(' ') {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
    }
}

fn text(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| {
        view.terminal()
            .map(|t| t.snapshot().text())
            .unwrap_or_default()
    })
}

#[gpui::test]
fn input_before_a_remote_session_lands_reaches_it_in_order(cx: &mut TestAppContext) {
    let mut options = TerminalOptions::new(std::env::temp_dir());
    let script = "read line; printf 'got[%s]\\n' \"$line\"; exec cat >/dev/null";
    options.shell = Some(("/bin/sh".into(), vec!["-c".into(), script.into()]));
    let (view, cx, _) = opening(cx, options);

    // Typed, pasted and composed, all while the open is in flight.
    press("e c h o space", cx);
    cx.write_to_clipboard(ClipboardItem::new_string("pasted".to_owned()));
    press(PASTE, cx);
    view.update_in(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx);
        view.replace_text_in_range(None, "日本", window, cx);
    });
    press("enter", cx);
    assert!(
        view.read_with(cx, |view, _| view.terminal().is_none()),
        "the open is still in flight"
    );

    until(cx, "the shell to read the line", |cx| {
        text(&view, cx).contains("got[echo pasted日本]")
    });
}

#[gpui::test]
fn input_before_a_remote_open_that_fails_is_dropped(cx: &mut TestAppContext) {
    let missing = std::env::temp_dir().join("tenmoku-remote-open-test-missing");
    let mut options = TerminalOptions::new(&missing);
    options.shell = Some(("/bin/sh".into(), vec!["-c".into(), "cat".into()]));
    let (view, cx, events) = opening(cx, options);

    press("l s enter", cx);
    until(cx, "the failed open's exit", |_| {
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, TerminalViewEvent::Exited(None)))
    });
    assert!(view.read_with(cx, |view, _| view.terminal().is_none()));
    // Nothing is held for a session that won't come.
    press("x", cx);
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.terminal().is_none()));
}
