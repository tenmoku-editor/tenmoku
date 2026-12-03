//! A program's OSC 52 write to the clipboard: only from the view with
//! keyboard focus (the default), at most 100 KiB, and never with `Never`.
//! Over a real pty.

// Unix only: the emulator is fed `/bin/sh` scripts. It is the same code on
// Windows, where ConPTY re-renders the stream (see fe-terminal's conpty.rs).
#![cfg(unix)]

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use fe_terminal_view::{
    CLIPBOARD_WRITE_MAX, ClipboardWrite, TerminalOptions, TerminalStyle, TerminalView,
    TerminalViewEvent,
};
use gpui::{
    ClipboardItem, Entity, Focusable as _, Hsla, TestAppContext, VisualTestContext, px, rgb, size,
};

fn style() -> TerminalStyle {
    let background: Hsla = rgb(0x101010).into();
    TerminalStyle {
        font_family: "Menlo".into(),
        font_size: px(14.),
        line_height: TerminalStyle::LINE_HEIGHT,
        background,
        foreground: rgb(0xd0d0d0).into(),
        cursor: rgb(0xffcc00).into(),
        selection: rgb(0x334466).into(),
        ansi: TerminalStyle::ansi_for(background),
        font_fallbacks: Vec::new(),
    }
}

/// A shell that says `ready`, waits for `go` to exist, writes `bytes` bytes
/// of `a` to the clipboard (OSC 52) and says `sent`.
fn writer(go: &Path, bytes: usize) -> TerminalOptions {
    let script = format!(
        "echo ready; while [ ! -e '{go}' ]; do sleep 0.05; done; \
         printf '\\033]52;c;%s\\007' \"$(head -c {bytes} /dev/zero | tr '\\0' a | base64 | tr -d '\\n')\"; \
         echo sent; sleep 30",
        go = go.display()
    );
    let mut options = TerminalOptions::new(std::env::temp_dir());
    options.shell = Some(("/bin/sh".to_owned(), vec!["-c".to_owned(), script]));
    options
}

fn screen(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.terminal().map(|t| t.snapshot().text()))
        .unwrap_or_default()
}

fn wait_for_line(view: &Entity<TerminalView>, cx: &mut VisualTestContext, line: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        if screen(view, cx).lines().any(|l| l == line) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {line:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn settle(cx: &mut VisualTestContext) {
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        thread::sleep(Duration::from_millis(10));
    }
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Runs a writer of `bytes` bytes in a view with `policy`, focused or not,
/// from a clipboard holding `before`. Returns the clipboard afterwards and
/// the characters the view said it wrote.
fn run(
    cx: &mut TestAppContext,
    policy: Option<ClipboardWrite>,
    focused: bool,
    bytes: usize,
) -> (Option<String>, Vec<usize>) {
    run_then(cx, policy, focused, bytes, |_, _| {})
}

/// [`run`], with `before_write` run once the writer is told to go.
fn run_then(
    cx: &mut TestAppContext,
    policy: Option<ClipboardWrite>,
    focused: bool,
    bytes: usize,
    before_write: impl FnOnce(&mut VisualTestContext, &Entity<TerminalView>),
) -> (Option<String>, Vec<usize>) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let options = writer(&go, bytes);
    let (view, cx) =
        cx.add_window_view(|window, cx| TerminalView::new(options, style(), window, cx).unwrap());
    cx.simulate_resize(size(px(800.), px(600.)));
    if let Some(policy) = policy {
        view.update(cx, |view, _| view.set_clipboard_write(policy));
    }
    let told = Rc::new(RefCell::new(Vec::new()));
    let sink = told.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, event: &TerminalViewEvent, _| {
            if let TerminalViewEvent::ClipboardWritten(chars) = event {
                sink.borrow_mut().push(*chars);
            }
        })
        .detach();
    });
    wait_for_line(&view, cx, "ready");
    if focused {
        let handle = view.read_with(cx, |view, cx| view.focus_handle(cx));
        cx.update(|window, cx| {
            window.activate_window();
            window.focus(&handle, cx)
        });
        settle(cx);
    }
    cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned()));
    before_write(cx, &view);
    std::fs::write(&go, "").unwrap();
    wait_for_line(&view, cx, "sent");
    settle(cx);
    let after = clipboard(cx);
    let told = told.borrow().clone();
    (after, told)
}

#[gpui::test]
fn an_unfocused_terminal_leaves_the_clipboard_alone(cx: &mut TestAppContext) {
    let (after, told) = run(cx, None, false, 12);
    assert_eq!(after.as_deref(), Some("before"));
    assert_eq!(told, Vec::<usize>::new());
}

#[gpui::test]
fn the_focused_terminal_sets_it_and_says_so(cx: &mut TestAppContext) {
    let (after, told) = run(cx, None, true, 12);
    assert_eq!(after.as_deref(), Some("aaaaaaaaaaaa"));
    assert_eq!(told, vec![12]);
}

#[gpui::test]
fn a_write_over_the_cap_is_dropped(cx: &mut TestAppContext) {
    let (after, told) = run(cx, None, true, CLIPBOARD_WRITE_MAX + 1);
    assert_eq!(after.as_deref(), Some("before"));
    assert_eq!(told, Vec::<usize>::new());
}

#[gpui::test]
fn a_write_at_the_cap_is_kept(cx: &mut TestAppContext) {
    let (after, told) = run(cx, None, true, CLIPBOARD_WRITE_MAX);
    assert_eq!(after.map(|text| text.len()), Some(CLIPBOARD_WRITE_MAX));
    assert_eq!(told, vec![CLIPBOARD_WRITE_MAX]);
}

#[gpui::test]
fn never_drops_every_write(cx: &mut TestAppContext) {
    let (after, told) = run(cx, Some(ClipboardWrite::Never), true, 12);
    assert_eq!(after.as_deref(), Some("before"));
    assert_eq!(told, Vec::<usize>::new());
}

#[gpui::test]
fn always_writes_without_focus(cx: &mut TestAppContext) {
    let (after, told) = run(cx, Some(ClipboardWrite::Always), false, 12);
    assert_eq!(after.as_deref(), Some("aaaaaaaaaaaa"));
    assert_eq!(told, vec![12]);
}

#[gpui::test]
fn a_terminal_that_lost_focus_since_the_last_frame_is_dropped(cx: &mut TestAppContext) {
    let (after, told) = run_then(cx, None, true, 12, |cx, _| {
        // Focus moves and no frame is drawn before the output arrives.
        cx.update(|window, cx| window.blur(cx));
    });
    assert_eq!(after.as_deref(), Some("before"));
    assert_eq!(told, Vec::<usize>::new());
}
