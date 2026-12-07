//! Input the owner queues ([`TerminalView::queue_input`]): written to the
//! session as it starts, before any key the user sends then, whether the
//! session is this machine's or a remote one still opening; written at once
//! to one already started.

#![cfg(unix)]

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use fe_terminal_view::{LocalPty, TerminalOptions, TerminalStyle, TerminalView};
use gpui::{
    AppContext as _, Entity, Focusable as _, Hsla, IntoElement, Keystroke, ParentElement as _,
    Styled as _, TestAppContext, VisualTestContext, div, px, rgb,
};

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

/// A shell that reads one line and prints it as `got[...]`.
fn options() -> TerminalOptions {
    let mut options = TerminalOptions::new(std::env::temp_dir());
    let script = "read line; printf 'got[%s]\\n' \"$line\"; exec cat >/dev/null";
    options.shell = Some(("/bin/sh".into(), vec!["-c".into(), script.into()]));
    options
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
/// view's first layout, and the session it starts, are the test's own.
struct Holder(Option<Entity<TerminalView>>);

impl gpui::Render for Holder {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

/// A focused view running [`options`] on this machine's pty, `remote` or
/// not, with `queued` queued before its first layout, and then laid out
/// once: a local session has started, a remote one is opening.
fn started<'a>(
    cx: &'a mut TestAppContext,
    remote: bool,
    queued: &str,
) -> (Entity<TerminalView>, &'a mut VisualTestContext) {
    // The pty's threads wake the view's event task.
    cx.executor().allow_parking();
    let (holder, cx) = cx.add_window_view(|_, _| Holder(None));
    let view = cx.update(|window, cx| {
        let view = cx.new(|cx| {
            TerminalView::new_on(options(), style(), Arc::new(LocalPty), remote, window, cx)
                .unwrap()
        });
        view.update(cx, |view, _| view.queue_input(queued.as_bytes().to_vec()));
        assert!(view.read(cx).terminal().is_none(), "nothing started yet");
        holder.update(cx, |holder, cx| {
            holder.0 = Some(view.clone());
            cx.notify();
        });
        window.focus(&view.focus_handle(cx), cx);
        window.draw(cx).clear(cx);
        view
    });
    let has_session = view.read_with(cx, |view, _| view.terminal().is_some());
    assert_eq!(has_session, !remote, "a local session starts at layout");
    (view, cx)
}

/// Dispatches `keys` without running the executor.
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
fn queued_bytes_come_before_a_key_sent_at_start(cx: &mut TestAppContext) {
    let (view, cx) = started(cx, false, "claude auth");
    // The first keys after the session started, before anything else ran.
    press("space x enter", cx);
    until(cx, "the shell to read the line", |cx| {
        text(&view, cx).contains("got[claude auth x]")
    });
}

#[gpui::test]
fn queued_bytes_come_before_keys_typed_while_a_remote_session_opens(cx: &mut TestAppContext) {
    let (view, cx) = started(cx, true, "claude auth");
    press("space x enter", cx);
    assert!(
        view.read_with(cx, |view, _| view.terminal().is_none()),
        "the open is still in flight"
    );
    until(cx, "the shell to read the line", |cx| {
        text(&view, cx).contains("got[claude auth x]")
    });
}

#[gpui::test]
fn queued_after_the_start_is_written_at_once(cx: &mut TestAppContext) {
    let (view, cx) = started(cx, false, "");
    press("a", cx);
    view.update(cx, |view, _| view.queue_input(b"b\r".to_vec()));
    until(cx, "the shell to read the line", |cx| {
        text(&view, cx).contains("got[ab]")
    });
}
