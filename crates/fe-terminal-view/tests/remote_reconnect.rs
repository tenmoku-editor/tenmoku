//! A remote view's terminal through a lost link (D § 7, § 11): it says it
//! is reconnecting and takes no typing, and after lost output it resets,
//! says so, and has the host redraw.
//!
//! The host is a fake: a socketpair the test writes output to and reads
//! input from, and a `PtyControl` that hands the test the link's watch and
//! records the resizes.

#![cfg(unix)]

use std::collections::HashMap;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitStatus;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use fe_terminal::{
    CellFlags, LinkNotice, LinkWatch, PtyControl, PtyEnds, PtyIo, PtySize, PtyStream, TerminalEvent,
};
use fe_terminal_view::{PtyHost, TerminalOptions, TerminalStyle, TerminalView};
use gpui::{
    AppContext as _, Entity, EntityInputHandler as _, Focusable as _, Hsla, IntoElement, Keystroke,
    ParentElement as _, Styled as _, TestAppContext, VisualTestContext, div, px, rgb,
};

const LINE: &str = "Output was lost while disconnected";

#[derive(Default)]
struct Heard {
    watch: Option<LinkWatch>,
    watch_now: Option<LinkWatch>,
    /// Whether to tell of a gap as the terminal first listens.
    gap_at_once: bool,
    /// Whether the link is found lost, and back, as the terminal first
    /// listens.
    blip_at_once: bool,
    resizes: Vec<PtySize>,
    /// Holds the next resize, and so the pty's loop, until it's sent to.
    hold_resize: Option<mpsc::Receiver<()>>,
}

struct FakeControl(Arc<Mutex<Heard>>);

impl PtyControl for FakeControl {
    fn resize(&mut self, size: PtySize) {
        let hold = {
            let mut heard = self.0.lock().unwrap();
            heard.resizes.push(size);
            heard.hold_resize.take()
        };
        if let Some(hold) = hold {
            let _ = hold.recv();
        }
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        None
    }

    fn kill(&mut self) {}

    fn watch_link(&mut self, mut watch: LinkWatch) {
        if !self.0.lock().unwrap().gap_at_once {
            self.0.lock().unwrap().watch = Some(watch);
            return;
        }
        // On a thread of its own: a gap waits for the terminal, which
        // isn't running yet.
        let heard = self.0.clone();
        thread::spawn(move || {
            watch(LinkNotice::Gap { lost: 1 });
            heard.lock().unwrap().watch = Some(watch);
        });
    }

    fn watch_link_now(&mut self, mut watch: LinkWatch) {
        let mut heard = self.0.lock().unwrap();
        if heard.blip_at_once {
            watch(LinkNotice::Reconnecting);
            watch(LinkNotice::Resumed);
        }
        heard.watch_now = Some(watch);
    }
}

/// The host's ends of the one pty a [`FakeHost`] opens.
struct FarEnds {
    io: UnixStream,
    _exited: UnixStream,
}

#[derive(Default)]
struct FakeHost {
    heard: Arc<Mutex<Heard>>,
    far: Arc<Mutex<Option<FarEnds>>>,
}

impl PtyHost for FakeHost {
    fn open(
        &self,
        _: Option<(String, Vec<String>)>,
        _: &Path,
        _: HashMap<String, String>,
        _: PtySize,
    ) -> io::Result<PtyIo> {
        let (io, far_io) = UnixStream::pair()?;
        let (exited, far_exited) = UnixStream::pair()?;
        far_io.set_nonblocking(true)?;
        *self.far.lock().unwrap() = Some(FarEnds {
            io: far_io,
            _exited: far_exited,
        });
        Ok(PtyIo {
            pid: 1,
            ends: PtyEnds::Stream(PtyStream {
                io,
                exited,
                control: Box::new(FakeControl(self.heard.clone())),
            }),
        })
    }
}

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

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// Draws until `done` holds. Panics after 5 s, naming `what`.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

struct Holder(Option<Entity<TerminalView>>);

impl gpui::Render for Holder {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

/// A focused remote view on a fake host, its session open.
struct Remote<'a> {
    view: Entity<TerminalView>,
    cx: &'a mut VisualTestContext,
    heard: Arc<Mutex<Heard>>,
    far: FarEnds,
}

impl<'a> Remote<'a> {
    fn open(cx: &'a mut TestAppContext) -> Remote<'a> {
        Self::open_on(
            FakeHost::default(),
            TerminalOptions::new("/on/the/host"),
            cx,
        )
    }

    fn open_on(host: FakeHost, options: TerminalOptions, cx: &'a mut TestAppContext) -> Remote<'a> {
        Self::open_typing(host, options, "", cx)
    }

    /// [`Self::open_on`], with `typed` typed while the session opens.
    fn open_typing(
        host: FakeHost,
        options: TerminalOptions,
        typed: &str,
        cx: &'a mut TestAppContext,
    ) -> Remote<'a> {
        // The pty's threads wake the view's event task.
        cx.executor().allow_parking();
        let host = Arc::new(host);
        let (heard, far) = (host.heard.clone(), host.far.clone());
        let (holder, cx) = cx.add_window_view(|_, _| Holder(None));
        // The open is queued by the first layout, and not yet run.
        let view = cx.update(|window, cx| {
            let view = cx
                .new(|cx| TerminalView::new_on(options, style(), host, true, window, cx).unwrap());
            view.update(cx, |view, cx| {
                view.set_link_labels(
                    Rc::new(|| "Reconnecting…".into()),
                    Rc::new(|| LINE.into()),
                    cx,
                );
            });
            holder.update(cx, |holder, cx| {
                holder.0 = Some(view.clone());
                cx.notify();
            });
            window.focus(&view.focus_handle(cx), cx);
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                assert!(view.terminal().is_none(), "the open is in flight");
                view.replace_text_in_range(None, typed, window, cx);
            });
            view
        });
        until(cx, "the session", |cx| {
            view.read_with(cx, |view, _| view.terminal().is_some())
        });
        let far = far.lock().unwrap().take().expect("an open");
        Remote {
            view,
            cx,
            heard,
            far,
        }
    }

    /// Writes `bytes` as the shell's output, without waiting for the
    /// terminal to read them.
    fn output(&mut self, bytes: &str) {
        self.far.io.write_all(bytes.as_bytes()).unwrap();
    }

    fn text(&mut self) -> String {
        self.view.read_with(self.cx, |view, _| {
            view.terminal().unwrap().snapshot().text()
        })
    }

    /// The scrollback and screen.
    fn all_text(&mut self) -> String {
        self.view
            .read_with(self.cx, |view, _| view.terminal().unwrap().output_text())
    }

    fn shows(&mut self, what: &str) {
        let view = self.view.clone();
        until(self.cx, what, |cx| {
            view.read_with(cx, |view, _| {
                view.terminal().unwrap().snapshot().text().contains(what)
            })
        });
    }

    /// Tells the terminal of the link, as the host's writer thread does: on
    /// a thread of its own, since a gap waits for the terminal.
    fn notice(&mut self, notice: LinkNotice) {
        let mut watch = self.heard.lock().unwrap().watch.take().expect("a watch");
        let telling = thread::spawn(move || {
            watch(notice);
            watch
        });
        let watch = telling.join().unwrap();
        self.heard.lock().unwrap().watch = Some(watch);
        draw(self.cx);
    }

    /// Tells the terminal of the link at once, out of step with the output.
    fn notice_now(&mut self, notice: LinkNotice) {
        let mut heard = self.heard.lock().unwrap();
        heard.watch_now.as_mut().expect("a watch")(notice);
        drop(heard);
        draw(self.cx);
    }

    /// The input the host has been sent since the last call, once `until`
    /// ends it.
    fn input_until(&mut self, end: &str) -> String {
        let mut got = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !got.ends_with(end.as_bytes()) {
            let mut buf = [0; 256];
            match self.far.io.read(&mut buf) {
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "no input ending {end:?}");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        }
        String::from_utf8(got).unwrap()
    }

    fn banner(&mut self) -> bool {
        draw(self.cx);
        self.cx.debug_bounds("terminal-reconnecting").is_some()
    }

    /// Types, pastes, composes and commits `text`, and presses enter.
    fn type_every_way(&mut self, text: &str) {
        self.view.update_in(self.cx, |view, window, cx| {
            view.replace_text_in_range(None, text, window, cx);
            view.paste(gpui::ClipboardItem::new_string(text.to_owned()), window, cx);
            view.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
        let enter = Keystroke::parse("enter").unwrap();
        self.cx
            .update(|window, cx| window.dispatch_keystroke(enter, cx));
    }
}

#[gpui::test]
fn reconnecting_is_shown_and_takes_no_typing(cx: &mut TestAppContext) {
    let mut remote = Remote::open(cx);
    remote.output("$ ");
    remote.shows("$");
    assert!(!remote.banner());

    remote.notice(LinkNotice::Reconnecting);
    assert!(remote.banner());
    assert!(
        remote
            .view
            .read_with(remote.cx, |view, _| view.is_reconnecting())
    );
    remote.type_every_way("lost");
    assert_eq!(
        remote
            .view
            .read_with(remote.cx, |view, _| view.marked_text().map(str::to_owned)),
        None
    );

    remote.notice(LinkNotice::Resumed);
    assert!(!remote.banner());
    remote.view.update_in(remote.cx, |view, window, cx| {
        view.replace_text_in_range(None, "kept", window, cx);
    });
    assert_eq!(remote.input_until("kept"), "kept");
}

#[gpui::test]
fn a_gap_resets_the_emulator_keeps_the_scrollback_says_so_and_resizes(cx: &mut TestAppContext) {
    let mut remote = Remote::open(cx);
    let rows = remote
        .view
        .read_with(remote.cx, |view, _| view.grid_size().unwrap());
    let scrolled: String = (0..usize::from(rows.rows) * 2)
        .map(|i| format!("line {i}\r\n"))
        .collect();
    remote.output(&scrolled);
    // A full-screen program that asked for bracketed paste and left a
    // colour and half an escape behind.
    remote.output("on screen\x1b[?1049h\x1b[?2004h\x1b[41mfull screen\x1b[3");
    remote.shows("full screen");

    remote.notice(LinkNotice::Reconnecting);
    // Output before the gap is all taken before the reset, read or not.
    remote.output("\x1b[0m\r\nlast before the gap\x1b[3");
    let resizes = remote.heard.lock().unwrap().resizes.len();
    remote.notice(LinkNotice::Resumed);
    remote.notice(LinkNotice::Gap { lost: 10 });

    let modes = remote.view.read_with(remote.cx, |view, _| {
        view.terminal().unwrap().snapshot().modes
    });
    assert!(!modes.alt_screen && !modes.bracketed_paste, "{modes:?}");
    let screen = remote.text();
    assert_eq!(screen.lines().next().unwrap().trim_end(), LINE);
    // The full-screen program's screen is left, what it wrote before the
    // gap with it.
    assert!(
        !screen.contains("full screen") && !screen.contains("last before"),
        "{screen}"
    );
    let all = remote.all_text();
    for kept in ["line 0\n", "on screen", LINE] {
        assert!(all.contains(kept), "{kept:?} in {all}");
    }
    let dim = remote.view.read_with(remote.cx, |view, _| {
        let snapshot = view.terminal().unwrap().snapshot();
        snapshot.rows[0][0].flags.contains(CellFlags::DIM)
    });
    assert!(dim, "the line is dim");

    // The pty is told its size again, so the program redraws, and what it
    // draws follows the line.
    let heard: Vec<PtySize> = remote.heard.lock().unwrap().resizes[resizes..].to_vec();
    let size = PtySize {
        rows: rows.rows,
        cols: rows.cols,
        cell_width: rows.cell_width,
        cell_height: rows.cell_height,
    };
    assert_eq!(heard, [size]);
    remote.output("redrawn");
    remote.shows("redrawn");
    let screen = remote.text();
    assert_eq!(screen.lines().nth(1).unwrap().trim_end(), "redrawn");
}

#[gpui::test]
fn without_a_gap_the_grid_is_an_uncut_runs(cx: &mut TestAppContext) {
    let parts = [
        "one\r\ntwo \x1b[3",
        "1mred\x1b[0m\r\n\x1b[?2004hthree",
        " more\r\nfour",
    ];
    let mut remote = Remote::open(cx);
    remote.output(parts[0]);
    remote.shows("two");
    remote.notice(LinkNotice::Reconnecting);
    remote.output(parts[1]);
    remote.shows("three");
    remote.notice(LinkNotice::Resumed);
    remote.output(parts[2]);
    remote.shows("four");
    let cut = remote
        .view
        .read_with(remote.cx, |view, _| view.terminal().unwrap().snapshot());

    let mut uncut_cx = cx.clone();
    let mut uncut = Remote::open(&mut uncut_cx);
    uncut.output(&parts.concat());
    uncut.shows("four");
    let uncut = uncut
        .view
        .read_with(uncut.cx, |view, _| view.terminal().unwrap().snapshot());
    assert_eq!(cut.rows, uncut.rows);
    assert_eq!(cut.modes, uncut.modes);
}

#[gpui::test]
fn the_terminals_events_say_what_became_of_the_link(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let host = FakeHost::default();
    let size = fe_terminal::GridSize {
        cols: 40,
        rows: 5,
        cell_width: 8,
        cell_height: 16,
    };
    let (terminal, events) =
        fe_terminal::Terminal::spawn_on(&host, TerminalOptions::new("/"), size, None).unwrap();
    let mut watch = host.heard.lock().unwrap().watch.take().expect("a watch");
    let notices = [
        LinkNotice::Reconnecting,
        LinkNotice::Resumed,
        LinkNotice::Gap { lost: 7 },
        LinkNotice::Reconnecting,
        LinkNotice::Ended,
    ];
    let mut down = Vec::new();
    for notice in notices {
        watch(notice);
        down.push(terminal.is_reconnecting());
    }
    assert_eq!(down, [true, false, false, true, false]);
    let mut said = Vec::new();
    while let Ok(event) = events.try_recv() {
        if event != TerminalEvent::Wakeup {
            said.push(event);
        }
    }
    assert_eq!(
        said,
        [
            TerminalEvent::Reconnecting,
            TerminalEvent::Resumed,
            TerminalEvent::Gap { lost: 7 },
            TerminalEvent::Reconnecting,
            TerminalEvent::LinkEnded,
        ]
    );
}

#[gpui::test]
fn typing_stops_as_the_link_is_lost_while_its_output_still_waits(cx: &mut TestAppContext) {
    let mut remote = Remote::open(cx);
    // The notice in step with the output never comes: it waits behind it.
    remote.notice_now(LinkNotice::Reconnecting);
    assert!(remote.banner());
    remote.type_every_way("lost");
    remote.notice_now(LinkNotice::Resumed);
    assert!(!remote.banner());
    remote.view.update_in(remote.cx, |view, window, cx| {
        view.replace_text_in_range(None, "kept", window, cx);
    });
    assert_eq!(remote.input_until("kept"), "kept");
}

#[gpui::test]
fn a_gap_as_the_session_starts_still_says_so(cx: &mut TestAppContext) {
    let host = FakeHost::default();
    host.heard.lock().unwrap().gap_at_once = true;
    let mut remote = Remote::open_on(host, TerminalOptions::new("/on/the/host"), cx);
    remote.shows(LINE);
}

#[gpui::test]
fn a_gap_evicts_nothing_from_a_full_scrollback(cx: &mut TestAppContext) {
    let mut options = TerminalOptions::new("/on/the/host");
    options.scrollback = 30;
    let mut remote = Remote::open_on(FakeHost::default(), options, cx);
    let lines: String = (0..200).map(|i| format!("line {i}\r\n")).collect();
    remote.output(&lines);
    remote.shows("line 199");
    let before = remote.all_text();
    assert!(!before.contains("line 0\n"), "the scrollback is full");

    remote.notice(LinkNotice::Gap { lost: 10 });
    let after = remote.all_text();
    assert!(
        after.starts_with(before.trim_end()),
        "{before:?} then {after:?}"
    );
    assert!(after.contains(LINE));
}

#[gpui::test]
fn typing_while_a_session_opens_is_not_replayed_after_a_lost_link(cx: &mut TestAppContext) {
    let host = FakeHost::default();
    host.heard.lock().unwrap().blip_at_once = true;
    let options = TerminalOptions::new("/on/the/host");
    let mut remote = Remote::open_typing(host, options, "lost", cx);
    remote.view.update_in(remote.cx, |view, window, cx| {
        view.replace_text_in_range(None, "kept", window, cx);
    });
    assert_eq!(remote.input_until("kept"), "kept");
}

#[gpui::test]
fn typing_while_a_session_opens_reaches_it(cx: &mut TestAppContext) {
    let options = TerminalOptions::new("/on/the/host");
    let mut remote = Remote::open_typing(FakeHost::default(), options, "held", cx);
    assert_eq!(remote.input_until("held"), "held");
}

#[gpui::test]
fn repeated_gaps_grow_a_full_scrollback_by_at_most_a_screen(cx: &mut TestAppContext) {
    let mut options = TerminalOptions::new("/on/the/host");
    options.scrollback = 30;
    let mut remote = Remote::open_on(FakeHost::default(), options, cx);
    let rows = remote.view.read_with(remote.cx, |view, _| {
        usize::from(view.grid_size().unwrap().rows)
    });
    let lines = |from: usize| -> String {
        (from..from + 200)
            .map(|i| format!("line {i}\r\n"))
            .collect()
    };
    remote.output(&lines(0));
    remote.shows("line 199");

    for _ in 0..5 {
        // A screenful with nothing scrolled, then a gap.
        remote.output("\x1b[H");
        remote.output(&"full\r\n".repeat(rows - 1));
        remote.notice(LinkNotice::Gap { lost: 10 });
    }
    let held = remote.all_text().lines().count();
    assert!(held <= 30 + 2 * rows, "{held} lines with {rows} rows");

    remote.output(&lines(1000));
    remote.shows("line 1199");
    let held = remote.all_text().lines().count();
    assert!(held <= 30 + rows, "{held} lines with {rows} rows");
}

#[gpui::test]
fn gaps_one_after_another_lose_none_of_the_history_before_them(cx: &mut TestAppContext) {
    let mut options = TerminalOptions::new("/on/the/host");
    options.scrollback = 30;
    let mut remote = Remote::open_on(FakeHost::default(), options, cx);
    let rows = remote.view.read_with(remote.cx, |view, _| {
        usize::from(view.grid_size().unwrap().rows)
    });
    let lines: String = (0..200).map(|i| format!("line {i}\r\n")).collect();
    remote.output(&lines);
    remote.shows("line 199");

    let mut history = Vec::new();
    for gap in 0..4 {
        // A screenful with nothing scrolled, then a gap.
        remote.output("\x1b[H\x1b[2K");
        let screen: String = (0..rows - 2)
            .map(|row| format!("gap {gap} row {row}\x1b[K\r\n"))
            .collect();
        remote.output(&screen);
        remote.shows(&format!("gap {gap} row {}", rows - 3));
        // What has scrolled off the screen, whose top row is this gap's.
        let top = format!("gap {gap} row 0");
        history = (remote.all_text().lines())
            .take_while(|line| *line != top)
            .map(str::to_owned)
            .collect();
        remote.notice(LinkNotice::Gap { lost: 10 });
        let after: Vec<String> = remote.all_text().lines().map(str::to_owned).collect();
        assert!(
            after.starts_with(&history),
            "gap {gap}: {history:?} then {after:?}"
        );
    }
    assert!(history.iter().any(|line| line.starts_with("gap 0 row")));

    // Each row scrolled in after them retires at most one more than itself.
    for scrolled in 1..4 {
        let before = remote.all_text();
        remote.output(&format!("\x1b[999;1H\r\nafter {scrolled}"));
        remote.shows(&format!("after {scrolled}"));
        let after = remote.all_text();
        assert_eq!(
            after.lines().next(),
            before.lines().nth(2),
            "row {scrolled}"
        );
    }
}

#[gpui::test]
fn a_late_notice_in_step_with_the_output_changes_nothing_said_at_once(cx: &mut TestAppContext) {
    let mut remote = Remote::open(cx);
    remote.notice_now(LinkNotice::Reconnecting);
    remote.notice_now(LinkNotice::Resumed);
    // The same, as the output before them is read at last.
    remote.notice(LinkNotice::Reconnecting);
    assert!(!remote.banner());
    remote.view.update_in(remote.cx, |view, window, cx| {
        view.replace_text_in_range(None, "kept", window, cx);
    });
    assert_eq!(remote.input_until("kept"), "kept");
}

#[test]
fn a_gap_redraws_at_the_size_of_the_latest_resize() {
    let host = FakeHost::default();
    let size = |cols| fe_terminal::GridSize {
        cols,
        rows: 5,
        cell_width: 8,
        cell_height: 16,
    };
    let (terminal, _events) =
        fe_terminal::Terminal::spawn_on(&host, TerminalOptions::new("/"), size(40), None).unwrap();
    let (release, hold) = mpsc::channel();
    host.heard.lock().unwrap().hold_resize = Some(hold);
    let cols = |host: &FakeHost| -> Vec<u16> {
        let heard = host.heard.lock().unwrap();
        heard.resizes.iter().map(|size| size.cols).collect()
    };
    let wait_for = |count: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while cols(&host).len() < count {
            assert!(Instant::now() < deadline, "{:?}", cols(&host));
            thread::sleep(Duration::from_millis(5));
        }
    };
    terminal.resize(size(50));
    wait_for(1);
    // With the loop held: a gap, and a resize after it.
    let mut watch = host.heard.lock().unwrap().watch.take().expect("a watch");
    let telling = thread::spawn(move || watch(LinkNotice::Gap { lost: 1 }));
    thread::sleep(Duration::from_millis(50));
    terminal.resize(size(60));
    release.send(()).unwrap();
    telling.join().unwrap();
    wait_for(3);
    assert_eq!(cols(&host), [50, 60, 60]);
}
