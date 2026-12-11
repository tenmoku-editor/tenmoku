//! A remote window whose link drops reconnects by itself (D § 7, § 11):
//! Reconnecting on the backoff's schedule, each attempt asking the daemon
//! to resume the session; the session resumed, the window's calls go on
//! and its open files are checked again; the grace over, or the session
//! gone, Disconnected, with Reconnect starting afresh.
//!
//! Over [`Served::dial_daemon`]: a tenmoku-server daemon in this process,
//! serving the mapped folder at [`HOST_ROOT`] (never this machine's files
//! at that path), whose sessions outlive their links for the grace on a
//! manual clock. The window's backoff runs on GPUI's test clock.

use std::{
    fs,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use fe_gpui::EditorView;
use fe_remote_proto::SessionToken;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::super::{panel, rows, toasts};
use super::{Daemon, HOST_ROOT, Served, app, choose, draw, neon, on_host, window_on};
use crate::{
    PillAction, PillState, Workbench,
    remote_window::{RemoteLink, link_of, pill_entity},
};

/// How long a cut link may take to be seen: far past a passing run.
const WAIT: Duration = Duration::from_secs(30);

/// `remote.reconnect_grace`'s default.
const GRACE: Duration = Duration::from_secs(10 * 60);

/// A window on the served folder, connected through the daemon, and its
/// host's link.
fn connected(
    served: &Served,
    cx: &mut TestAppContext,
) -> (
    Daemon,
    Entity<Workbench>,
    VisualTestContext,
    Entity<RemoteLink>,
) {
    app(cx);
    let daemon = cx.update(|cx| served.dial_daemon(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    quiet(&workbench, &mut vcx);
    let link = link(&mut vcx);
    assert!(
        matches!(state(&link, &mut vcx), PillState::Connected { .. }),
        "connected"
    );
    (daemon, workbench, vcx, link)
}

/// Stops `workbench`'s tree asking about its repository every 2 s: the
/// test's thread runs background work, and a stat waiting on a link that's
/// down would hold it, with nothing left to bring the link back. Calls made
/// while the link is down are the test's own.
fn quiet(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let panel = panel(workbench, cx);
    panel.update(cx, |panel, _| panel.stop_polling_repository());
}

fn link(cx: &mut VisualTestContext) -> Entity<RemoteLink> {
    let host = fe_host::HostId::ssh("neon").unwrap();
    cx.update(|_, cx| link_of(&host, cx))
        .expect("the host's link")
}

fn state(link: &Entity<RemoteLink>, cx: &mut VisualTestContext) -> PillState {
    link.read_with(cx, |link, _| link.pill_state())
}

/// The session the window is on.
fn session(link: &Entity<RemoteLink>, cx: &mut VisualTestContext) -> SessionToken {
    let conn = link
        .read_with(cx, |link, _| link.conn())
        .expect("connected");
    conn.current().expect("a connection").welcome().session
}

/// Cuts the link, as a dropped network does, and lets the window see it.
fn drop_link(daemon: &Daemon, link: &Entity<RemoteLink>, cx: &mut VisualTestContext) {
    let conn = link
        .read_with(cx, |link, _| link.conn())
        .expect("connected");
    let connection = conn.current().expect("a connection");
    daemon.cut();
    let until = Instant::now() + WAIT;
    while connection.mux().lost().is_none() && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(connection.mux().lost().is_some(), "the link ended");
    draw(cx);
}

/// Moves the window's clock on by `by`, running what falls due.
fn wait(by: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(by);
    draw(cx);
}

fn reconnecting(attempt: u32, next_in: u64) -> PillState {
    PillState::Reconnecting {
        attempt,
        next_in: Duration::from_secs(next_in),
    }
}

fn dials(served: &Served) -> usize {
    served.dials.lock().unwrap().len()
}

/// How many times the host was asked `call` at `path`.
fn asked(served: &Served, call: &str, path: &Path) -> usize {
    (served.calls.lock().unwrap().iter())
        .filter(|(c, p)| *c == call && p == path)
        .count()
}

/// Opens the host's `rel` in a tab of `workbench`, read through the
/// window's hosts (a tab's own open of a remote file is T2260's).
fn open_tab(
    workbench: &Entity<Workbench>,
    rel: &str,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let path = on_host(rel);
    let hosts = workbench.read_with(cx, |workbench, _| workbench.hosts.clone());
    let buffer = crate::loader::read_on(&*hosts.fs, path.clone())
        .unwrap()
        .unwrap();
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    pane.update(cx, |pane, cx| {
        pane.add(fe_editor::EditorModel::new(buffer, Some(path)), cx)
    });
    draw(cx);
    pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap())
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

/// The pill's accessible name in `workbench`'s window.
fn pill_name(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    let id = workbench.entity_id();
    let pill = cx
        .update(|_, cx| pill_entity(id, cx))
        .expect("a remote window");
    pill.read_with(cx, |pill, cx| pill.name(cx).to_string())
}

/// What `workbench`'s pill has announced, in order.
fn said(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let id = workbench.entity_id();
    let pill = cx
        .update(|_, cx| pill_entity(id, cx))
        .expect("a remote window");
    pill.read_with(cx, |pill, _| {
        pill.said().iter().map(ToString::to_string).collect()
    })
}

#[gpui::test]
fn a_lost_link_reconnects_on_the_backoff_resuming_the_session(cx: &mut TestAppContext) {
    let served = Served::new(&[("a/x.txt", "one\n"), ("b/y.txt", "\n")]);
    app(cx);
    let daemon = cx.update(|cx| served.dial_daemon(cx));
    let (a, mut acx) = window_on(&neon(&on_host("a")), cx);
    let (b, mut bcx) = window_on(&neon(&on_host("b")), cx);
    quiet(&a, &mut acx);
    quiet(&b, &mut bcx);
    let link = link(&mut acx);
    let token = session(&link, &mut acx);
    let editor = open_tab(&a, "a/x.txt", &mut acx);
    let cx = &mut acx;

    drop_link(&daemon, &link, cx);
    // Every window on the host: they share the link, each its pill.
    assert_eq!(state(&link, cx), reconnecting(1, 1));
    assert_eq!(pill_name(&a, cx), "Remote: neon, reconnecting");
    assert_eq!(pill_name(&b, &mut bcx), "Remote: neon, reconnecting");

    // Typing carries on while the link is down.
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_input("typed ");
    draw(cx);
    assert_eq!(text(&editor, cx), "typed one\n");

    // The host doesn't answer for two attempts: the waits double.
    daemon.set_down(true);
    let before = dials(&served);
    wait(Duration::from_millis(999), cx);
    assert_eq!(dials(&served), before, "not before its wait is out");
    wait(Duration::from_millis(1), cx);
    assert_eq!(dials(&served), before + 1);
    assert_eq!(state(&link, cx), reconnecting(2, 2));
    wait(Duration::from_secs(2), cx);
    assert_eq!(state(&link, cx), reconnecting(3, 4));
    daemon.set_down(false);
    wait(Duration::from_secs(4), cx);

    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_eq!(dials(&served), before + 3);
    // Each attempt asked to resume the session, and the daemon did.
    let resumes = daemon.resumes.lock().unwrap().clone();
    assert_eq!(resumes[resumes.len() - 3..], [Some(token); 3]);
    assert_eq!(session(&link, cx), token);
    assert_eq!(text(&editor, cx), "typed one\n", "the edit is kept");
    assert_eq!(pill_name(&b, &mut bcx), "Remote: neon, connected");
}

#[gpui::test]
fn reconnect_now_dials_at_once_and_disconnect_stops_reconnecting(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    drop_link(&daemon, &link, cx);
    assert_eq!(state(&link, cx), reconnecting(1, 1));

    // Reconnect Now: no wait.
    daemon.set_down(true);
    let before = dials(&served);
    choose(&workbench, PillAction::ReconnectNow, cx);
    assert_eq!(dials(&served), before + 1, "dialed at once");
    assert_eq!(state(&link, cx), reconnecting(2, 2));

    // Disconnect: no attempt comes after.
    choose(&workbench, PillAction::Disconnect, cx);
    assert_eq!(state(&link, cx), PillState::Disconnected);
    wait(Duration::from_secs(60), cx);
    assert_eq!(dials(&served), before + 1, "stopped");
    assert_eq!(state(&link, cx), PillState::Disconnected);
}

#[gpui::test]
fn a_sign_in_prompt_waiting_pauses_the_schedule(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    drop_link(&daemon, &link, cx);
    // The attempt starts, and ssh asks for a password: the test's thread
    // can't run a dial that waits on the prompt, so the dial is held and
    // reports the prompt as its connect would.
    link.update(cx, |link, cx| {
        link.reconnect_now(cx);
        link.stall_dial();
        link.dial_reports(PillState::NeedsSignIn, cx);
    });
    draw(cx);
    assert_eq!(state(&link, cx), PillState::NeedsSignIn);
    let before = dials(&served);
    wait(Duration::from_secs(120), cx);
    assert_eq!(dials(&served), before, "no attempt while the prompt waits");
    assert_eq!(state(&link, cx), PillState::NeedsSignIn);

    // Answered: the attempt carries on as Reconnecting.
    link.update(cx, |link, cx| link.dial_reports(PillState::Connecting, cx));
    draw(cx);
    assert_eq!(state(&link, cx), reconnecting(1, 0));

    // Disconnect while it does: stopped.
    choose(&workbench, PillAction::Disconnect, cx);
    assert_eq!(state(&link, cx), PillState::Disconnected);
}

#[gpui::test]
fn a_resume_reruns_waiting_reads_and_checks_open_files(cx: &mut TestAppContext) {
    let served = Served::new(&[
        ("clean.txt", "one\n"),
        ("dirty.txt", "one\n"),
        ("r.txt", "r\n"),
    ]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    let clean = open_tab(&workbench, "clean.txt", cx);
    let dirty = open_tab(&workbench, "dirty.txt", cx);
    dirty.update(cx, |editor, cx| {
        editor.model_mut().insert("mine ");
        cx.notify();
    });
    drop_link(&daemon, &link, cx);

    // A read while the link is down waits for the next connection.
    let hosts = workbench.read_with(cx, |workbench, _| workbench.hosts.clone());
    let path = on_host("r.txt");
    let reads = asked(&served, "read", &path);
    let reading = thread::spawn({
        let (fs, path) = (hosts.fs.clone(), path.clone());
        move || fs.read(&path).map(|(bytes, _)| bytes)
    });
    // Let it reach the link before the link is back, though it reads the
    // same if it doesn't.
    thread::sleep(Duration::from_millis(100));
    // Changed on the host meanwhile, each a different length so its stamp
    // differs.
    fs::write(served.real("clean.txt"), "theirs, clean\n").unwrap();
    fs::write(served.real("dirty.txt"), "theirs, dirty\n").unwrap();

    wait(Duration::from_secs(1), cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_eq!(reading.join().unwrap().unwrap(), b"r\n");
    assert_eq!(
        asked(&served, "read", &path),
        reads + 1,
        "run once, resumed"
    );

    // The open files, checked as on focus: the clean one reloads, the
    // edited one asks.
    assert_eq!(text(&clean, cx), "theirs, clean\n");
    assert!(served.asked("stat", &on_host("dirty.txt")));
    assert_eq!(
        cx.pending_prompt().map(|(question, _)| question).as_deref(),
        Some("“dirty.txt” changed on disk.")
    );
    assert_eq!(text(&dirty, cx), "mine one\n", "nothing until answered");
    cx.simulate_prompt_answer("Keep Mine");
    draw(cx);
    assert_eq!(text(&dirty, cx), "mine one\n");
}

#[gpui::test]
fn the_grace_ending_disconnects_and_reconnect_starts_afresh(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    let panel = panel(&workbench, cx);
    assert_eq!(rows(&panel, cx), [(0, "a.txt".to_owned())]);
    drop_link(&daemon, &link, cx);
    daemon.set_down(true);

    // The waits until the grace, none ending after it.
    let mut waits = Vec::new();
    while let PillState::Reconnecting { next_in, .. } = state(&link, cx) {
        waits.push(next_in.as_secs());
        wait(next_in, cx);
    }
    assert_eq!(waits[..6], [1, 2, 4, 8, 15, 30]);
    assert_eq!(waits.iter().sum::<u64>(), GRACE.as_secs());
    assert_eq!(state(&link, cx), PillState::Disconnected);
    assert!(
        (toasts(&workbench, cx).iter()).any(|toast| toast.starts_with("Disconnected from neon.")),
        "{:?}",
        toasts(&workbench, cx)
    );

    // Reconnect: a fresh session, and the tree lists again.
    daemon.set_down(false);
    fs::write(served.real("added.txt"), "\n").unwrap();
    choose(&workbench, PillAction::Reconnect, cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_eq!(daemon.resumes.lock().unwrap().last(), Some(&None));
    assert_eq!(
        rows(&panel, cx),
        [(0, "a.txt".to_owned()), (0, "added.txt".to_owned())]
    );
}

#[gpui::test]
fn a_fresh_session_on_reconnect_disconnects(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    let token = session(&link, cx);
    drop_link(&daemon, &link, cx);
    // The daemon's grace for it is over before the first attempt.
    daemon.clock.advance(tenmoku_server::GRACE);
    wait(Duration::from_secs(1), cx);
    assert_eq!(daemon.resumes.lock().unwrap().last(), Some(&Some(token)));
    assert_eq!(state(&link, cx), PillState::Disconnected);
    let menu = crate::remote_pill::Pill {
        host: "neon",
        state: &PillState::Disconnected,
    }
    .menu();
    assert!(menu.contains(&PillAction::Reconnect));

    choose(&workbench, PillAction::Reconnect, cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_ne!(session(&link, cx), token);
}

#[gpui::test]
fn a_lost_link_shows_one_toast_a_resume_resolves(cx: &mut TestAppContext) {
    let served = Served::new(&[("a/x.txt", "\n"), ("b/y.txt", "\n")]);
    app(cx);
    let daemon = cx.update(|cx| served.dial_daemon(cx));
    let (a, mut acx) = window_on(&neon(&on_host("a")), cx);
    let (b, mut bcx) = window_on(&neon(&on_host("b")), cx);
    quiet(&a, &mut acx);
    quiet(&b, &mut bcx);
    let link = link(&mut acx);
    drop_link(&daemon, &link, &mut acx);

    let lost = "Lost connection to neon. Reconnecting…";
    let shown: Vec<String> = [toasts(&a, &mut acx), toasts(&b, &mut bcx)].concat();
    assert_eq!(shown, [lost], "one toast for the host's windows");
    let kept = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| {
        let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
        layer.read_with(cx, |layer, _| {
            (layer.inbox().all().iter())
                .filter(|kept| kept.title == lost)
                .map(|kept| kept.state)
                .collect::<Vec<_>>()
        })
    };
    let open = crate::workbench::toast::notification_inbox::State::Open;
    let (in_a, in_b) = (kept(&a, &mut acx), kept(&b, &mut bcx));
    assert_eq!([in_a, in_b].concat(), [open], "kept in an inbox");

    wait(Duration::from_secs(1), &mut acx);
    assert!(matches!(
        state(&link, &mut acx),
        PillState::Connected { .. }
    ));
    let resolved = [kept(&a, &mut acx), kept(&b, &mut bcx)].concat();
    assert_eq!(resolved.len(), 1, "still kept");
    assert_ne!(resolved[0], open, "resolved");
    assert!(!toasts(&a, &mut acx).iter().any(|toast| toast == lost));
}

#[gpui::test]
fn a_forwards_listener_stays_across_a_reconnect(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, _workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    // Something listening on the host (this machine, the daemon being in
    // this process), echoing.
    let echo = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = echo.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in echo.incoming() {
            let Ok(mut stream) = stream else { return };
            thread::spawn(move || {
                let mut bytes = [0; 64];
                while let Ok(n) = stream.read(&mut bytes) {
                    if n == 0 || stream.write_all(&bytes[..n]).is_err() {
                        return;
                    }
                }
            });
        }
    });
    let conn = link
        .read_with(cx, |link, _| link.conn())
        .expect("connected");
    let forwards = fe_remote_client::Forwards::new(conn, Vec::new());
    let forward = forwards
        .forward(fe_remote_client::PortSpec {
            host: port,
            local: 0,
        })
        .unwrap();
    let echoes = |stream: &mut TcpStream| {
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.write_all(b"hi").unwrap();
        let mut back = [0; 2];
        stream.read_exact(&mut back).is_ok() && back == *b"hi"
    };
    let mut before = TcpStream::connect(forward.local).unwrap();
    assert!(echoes(&mut before));

    drop_link(&daemon, &link, cx);
    // Its connection drops with the link, and the listener stays.
    let mut rest = Vec::new();
    match before.read_to_end(&mut rest) {
        Ok(_) => assert!(rest.is_empty(), "{rest:?}"),
        Err(error) => assert!(
            !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
            "the connection stayed: {error}"
        ),
    }
    assert_eq!(forwards.list(), std::slice::from_ref(&forward));

    wait(Duration::from_secs(1), cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_eq!(
        forwards.list(),
        std::slice::from_ref(&forward),
        "the same listener"
    );
    let mut after = TcpStream::connect(forward.local).unwrap();
    assert!(echoes(&mut after), "relayed on the resumed link");
}

#[gpui::test]
fn a_reconnect_that_reinstalls_shows_installing_then_resumes(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    let token = session(&link, cx);
    // The host's server is missing: the attempt uploads it, as the
    // connector reports, then the daemon, still up, resumes the session.
    drop_link(&daemon, &link, cx);
    daemon.steps.lock().unwrap().extend([
        PillState::Connecting,
        PillState::Installing { percent: Some(40) },
        PillState::Connecting,
    ]);
    wait(Duration::from_secs(1), cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_eq!(session(&link, cx), token, "resumed");
    let said = said(&workbench, cx);
    let tail = &said[said.len() - 4..];
    assert_eq!(
        tail,
        [
            "Remote: neon, reconnecting",
            "Remote: neon, installing the server",
            "Remote: neon, reconnecting",
            "Remote: neon, connected",
        ]
    );

    // Another build, whose daemon never had the session: a fresh one,
    // which Reconnect starts.
    drop_link(&daemon, &link, cx);
    daemon.clock.advance(tenmoku_server::GRACE);
    daemon.steps.lock().unwrap().extend([
        PillState::Installing { percent: None },
        PillState::Connecting,
    ]);
    wait(Duration::from_secs(1), cx);
    assert_eq!(state(&link, cx), PillState::Disconnected);
    choose(&workbench, PillAction::Reconnect, cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    assert_ne!(session(&link, cx), token, "fresh");
}

#[gpui::test]
fn the_grace_ends_an_attempt_that_hangs_or_waits_on_a_prompt(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    let (daemon, workbench, mut vcx, link) = connected(&served, cx);
    let cx = &mut vcx;
    // An attempt whose handshake never ends: held, as a test's thread
    // can't leave a dial waiting.
    drop_link(&daemon, &link, cx);
    link.update(cx, |link, cx| {
        link.reconnect_now(cx);
        link.stall_dial();
    });
    draw(cx);
    wait(GRACE - Duration::from_secs(1), cx);
    assert_eq!(state(&link, cx), reconnecting(1, 0), "still trying");
    wait(Duration::from_secs(1), cx);
    assert_eq!(
        state(&link, cx),
        PillState::Disconnected,
        "the grace is over"
    );

    // An attempt whose sign-in prompt waits: the same.
    choose(&workbench, PillAction::Reconnect, cx);
    assert!(matches!(state(&link, cx), PillState::Connected { .. }));
    drop_link(&daemon, &link, cx);
    link.update(cx, |link, cx| {
        link.reconnect_now(cx);
        link.stall_dial();
        link.dial_reports(PillState::NeedsSignIn, cx);
    });
    draw(cx);
    wait(GRACE - Duration::from_secs(1), cx);
    assert_eq!(state(&link, cx), PillState::NeedsSignIn);
    wait(Duration::from_secs(1), cx);
    assert_eq!(state(&link, cx), PillState::Disconnected);
    // Nothing comes of the attempt after.
    wait(Duration::from_secs(60), cx);
    assert_eq!(state(&link, cx), PillState::Disconnected);
}

#[gpui::test]
fn sign_in_brings_forward_the_window_a_reconnect_prompts_in(cx: &mut TestAppContext) {
    let served = Served::new(&[("a/x.txt", "\n"), ("b/y.txt", "\n")]);
    app(cx);
    let daemon = cx.update(|cx| served.dial_daemon(cx));
    let (a, mut acx) = window_on(&neon(&on_host("a")), cx);
    let (b, mut bcx) = window_on(&neon(&on_host("b")), cx);
    quiet(&a, &mut acx);
    quiet(&b, &mut bcx);
    let link = link(&mut acx);
    let a_window = acx.update(|window, _| window.window_handle());
    let b_window = bcx.update(|window, _| window.window_handle());
    drop_link(&daemon, &link, &mut acx);

    // An attempt that fails prompts in the host's first window.
    daemon.set_down(true);
    choose(&a, PillAction::ReconnectNow, &mut acx);
    assert_eq!(
        link.read_with(&acx, |link, _| link.prompting()),
        Some(a_window)
    );

    // That window closes: the next attempt prompts in the other, and Sign
    // In brings that one forward.
    drop(a);
    acx.update(|window, _| window.remove_window());
    draw(&mut bcx);
    let cx = &mut bcx;
    link.update(cx, |link, cx| {
        link.reconnect_now(cx);
        link.stall_dial();
        link.dial_reports(PillState::NeedsSignIn, cx);
    });
    draw(cx);
    assert_eq!(
        link.read_with(cx, |link, _| link.prompting()),
        Some(b_window)
    );
    choose(&b, PillAction::SignIn, cx);
    let active = cx.update(|_, cx| cx.active_window());
    assert_eq!(active, Some(b_window));
}
