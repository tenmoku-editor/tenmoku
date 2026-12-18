//! The Open Remote sheet's Host and Connecting steps (design § 2.1, § 2.2,
//! § 3; design-system.md "The Open Remote sheet"), opened over a local
//! window through its `pub(crate)` entry, connecting through
//! `crate::set_dialer`'s stand-ins.
//!
//! A dial that holds runs on a thread of its own
//! (`remote_window::dial_on_threads`): the test waits for it at each step
//! with the executor parked ([`wait`], [`when`]), and lets it go on, so
//! nothing here sleeps.

#![cfg(unix)]

use std::{
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread,
};

use fe_config::recent::{self, Entry, ProjectLocation};
use fe_git::{AskpassRequest, askpass::Withdrawn};
use fe_gpui::{EditorSettings, EditorTheme};
use fe_remote_client::{Asset, ConnectError, Failed, Fetching, Probe, State};
use fe_test_support::{draw, press, type_text};
use gpui::{App, AppContext as _, Entity, TestAppContext, VisualTestContext, px};

use super::remote_window::{HOST_ROOT, Served, open_window};
use crate::{
    ConnectStep, Dial, Launch, PillState, Workbench,
    git_askpass::GIT_ASKPASS,
    remote_connect::{
        ConnectSheet, REMOTE_CONNECT, open_connect_sheet, record_typed_host, set_host_files,
    },
    remote_connect_hosts::TypedHistory,
    remote_window::{current_dialer, dial_on_threads, link_of},
};

/// A local window with no folder, its sheet's suggestions read from `dir`:
/// Open Recent has `ssh://neon/srv/app`, the ssh config `neon` and
/// `neptune` with their `HostName`s and `box` without, and the typed
/// history `nebula`.
fn window<'a>(
    dir: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let recent_file = dir.join("recent.toml");
    let location = ProjectLocation::parse("ssh://neon/srv/app").unwrap();
    recent::record(&recent_file, Entry::Location(&location)).unwrap();
    let config = dir.join("ssh_config");
    std::fs::write(
        &config,
        "Host neon\n  HostName neon.tailnet.ts.net\nHost neptune\n  HostName 10.0.0.9\nHost box\n",
    )
    .unwrap();
    let typed = typed_file(dir);
    TypedHistory {
        hosts: vec!["nebula".into()],
    }
    .save(&typed)
    .unwrap();
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = super::open(cx, launch);
    cx.update(|window, cx| {
        window.activate_window();
        crate::workbench::recent_picker::set_recent_file(cx, recent_file);
        set_host_files(cx, config, typed);
    });
    (workbench, cx)
}

/// Where [`window`] keeps the typed history.
fn typed_file(dir: &Path) -> std::path::PathBuf {
    dir.join("typed-hosts.txt")
}

/// Another local window with no folder, beside `cx`'s.
fn another_window(cx: &mut VisualTestContext) -> (Entity<Workbench>, VisualTestContext) {
    local_window(None, &mut cx.cx)
}

/// A local window, with no tabs, on `root` or on no folder.
pub(super) fn local_window(
    root: Option<std::path::PathBuf>,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, VisualTestContext) {
    let window = cx.update(|cx| {
        cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            let launch = Launch { root, file: None };
            let (hosts, settings) = (crate::local_hosts(), EditorSettings::default());
            cx.new(|cx| Workbench::with_hosts(launch, hosts, theme, settings, window, cx))
        })
        .unwrap()
    });
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _| window.activate_window());
    draw(&mut vcx);
    (workbench, vcx)
}

/// Opens the sheet over `workbench`'s window and draws it.
fn sheet(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<ConnectSheet> {
    let sheet = cx.update(|window, cx| open_connect_sheet(workbench, window, cx));
    draw(cx);
    sheet
}

/// The modal showing in `workbench`'s window.
fn modal(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<kiln_shell::ModalId> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.shell().read(cx).modals().read(cx).modal()
    })
}

fn neon() -> fe_host::HostId {
    fe_host::HostId::ssh("neon").unwrap()
}

fn neon_link(cx: &mut VisualTestContext) -> Option<Entity<crate::remote_window::RemoteLink>> {
    cx.update(|_, cx| link_of(&neon(), cx))
}

/// Waits, the executor parked until another thread sends, for what
/// `received` gets next; then draws.
pub(super) fn wait<T>(received: &async_channel::Receiver<T>, cx: &mut VisualTestContext) -> T {
    let got = (cx.foreground_executor().clone())
        .block_test(received.recv())
        .expect("the sender is still there");
    draw(cx);
    got
}

/// Waits for `entity` to be `done`, as it tells its observers; then draws.
pub(super) fn when<T: 'static>(
    entity: &Entity<T>,
    done: impl Fn(&T, &App) -> bool + 'static,
    cx: &mut VisualTestContext,
) {
    let done = Rc::new(done);
    if entity.read_with(cx, |entity, cx| done(entity, cx)) {
        return draw(cx);
    }
    let (sent, received) = async_channel::unbounded();
    let _observing = cx.update(|_, cx| {
        let done = done.clone();
        cx.observe(entity, move |entity, cx| {
            if done(entity.read(cx), cx) {
                sent.try_send(()).ok();
            }
        })
    });
    wait(&received, cx);
}

/// Waits for the window's sign-in prompt to show.
fn when_prompted(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let layer = workbench.read_with(cx, |workbench, cx| {
        workbench.shell().read(cx).modals().clone()
    });
    when(&layer, |layer, _| layer.modal() == Some(GIT_ASKPASS), cx);
}

/// Has the sheet's prompts asked in its window, as the app's askpass does.
fn askpass(dir: &Path, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        let helper = vec!["tenmoku".into(), "--askpass".into()];
        crate::git_askpass::set_git_askpass(cx, helper, dir.join("askpass"))
    });
}

/// Asks `dial`'s sign-in for a password, as ssh's askpass does: blocks
/// until it's answered or cancelled.
fn sign_in(dial: &Dial) -> Option<String> {
    let sign_in = dial.sign_in.as_ref().expect("the window's sign-in");
    let request = AskpassRequest {
        remote: "neon".into(),
        prompt: "Password:".into(),
    };
    (sign_in.answer)(&request, &Withdrawn::default())
}

/// The status line as the sheet draws it.
fn status(sheet: &Entity<ConnectSheet>, cx: &mut VisualTestContext) -> Option<String> {
    sheet.read_with(cx, |sheet, cx| sheet.status_line(cx))
}

/// The bar's fill, as drawn: none without a bar.
fn bar_fill(cx: &mut VisualTestContext) -> Option<f32> {
    let bar = cx.debug_bounds("remote-connect-bar")?;
    let fill = cx.debug_bounds("remote-connect-bar-fill")?;
    assert_eq!(bar.size.width, px(72.), "the operation in progress's bar");
    assert_eq!(bar.size.height, px(4.));
    Some(f32::from(fill.size.width) / f32::from(bar.size.width))
}

/// What a dial was given: a session to resume, and a sign-in to ask in.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Given {
    pub(super) resume: bool,
    pub(super) sign_in: bool,
}

/// A dial that, on its own thread, waits for its cancel; it tells `started`
/// what it was given once it waits, after asking for a sign-in first if
/// `ask`, and `ended` whether it was cancelled.
pub(super) fn cancel_waiting(
    ask: bool,
    cx: &mut VisualTestContext,
) -> (
    async_channel::Receiver<Given>,
    async_channel::Receiver<bool>,
) {
    let (started, waiting) = async_channel::unbounded();
    let (ended, cancelled) = async_channel::unbounded();
    cx.update(|_, cx| {
        dial_on_threads(cx);
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                if ask {
                    assert_eq!(sign_in(&dial), None, "the prompt was cancelled");
                }
                let given = Given {
                    resume: dial.resume.is_some(),
                    sign_in: dial.sign_in.is_some(),
                };
                started.send_blocking(given).ok();
                futures::executor::block_on(dial.cancel.cancelled());
                ended.send_blocking(dial.cancel.is_cancelled()).ok();
                Err(Failed {
                    error: ConnectError::Cancelled {
                        host: "neon".into(),
                    },
                    log: String::new(),
                })
            }),
        )
    });
    (waiting, cancelled)
}

#[gpui::test]
fn host_step(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = window(dir.path(), cx);
    let sheet = sheet(&workbench, cx);
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    let bounds = cx.debug_bounds("remote-connect-sheet").expect("the sheet");
    assert_eq!(bounds.size.width, px(520.));
    assert!(
        !sheet.read_with(cx, |sheet, _| sheet.is_connecting()),
        "on Host"
    );
    // Connect is off on an empty field: Enter does nothing.
    assert!(!sheet.read_with(cx, |sheet, cx| sheet.can_connect(cx)));
    press("enter", cx);
    assert_eq!(sheet.read_with(cx, |sheet, _| sheet.not_host_text()), None);

    // Typing lists the suggestions with their HostName and source:
    // recent first, then the ssh config's, then the typed.
    type_text("ne", cx);
    assert!(sheet.read_with(cx, |sheet, cx| sheet.can_connect(cx)));
    let shown = |cx: &mut VisualTestContext| sheet.read_with(cx, |sheet, _| sheet.shown_rows());
    let row = |host: &str, hostname: Option<&str>, source: &str| {
        (
            host.to_owned(),
            hostname.map(str::to_owned),
            source.to_owned(),
        )
    };
    assert_eq!(
        shown(cx),
        [
            row("neon", Some("neon.tailnet.ts.net"), "recent"),
            row("neptune", Some("10.0.0.9"), "ssh config"),
            row("nebula", None, "typed"),
        ]
    );
    assert!(
        cx.debug_bounds("remote-connect-hosts").is_some(),
        "the list is drawn"
    );

    // ↓ ↓ then Tab takes the second row, and the list closes.
    press("down down tab", cx);
    let text = |cx: &mut VisualTestContext| sheet.read_with(cx, |sheet, cx| sheet.host_text(cx));
    assert_eq!(text(cx), "neptune");
    assert_eq!(shown(cx), []);
    assert!(cx.debug_bounds("remote-connect-hosts").is_none());
    // Tab with nothing selected takes the first.
    // Cleared key by key: select-all is cmd-a on macOS and ctrl-a on Linux.
    press(&["backspace"; 7].join(" "), cx);
    type_text("ne", cx);
    press("tab", cx);
    assert_eq!(text(cx), "neon");

    // A malformed value: Connect shows Not an ssh host, and connects
    // nothing, until the field changes.
    press(&["backspace"; 4].join(" "), cx);
    type_text("ne on", cx);
    press("enter", cx);
    let not_host =
        |cx: &mut VisualTestContext| sheet.read_with(cx, |sheet, _| sheet.not_host_text());
    assert_eq!(not_host(cx).as_deref(), Some("Not an ssh host"));
    assert!(cx.debug_bounds("remote-connect-not-host").is_some());
    assert!(cx.debug_bounds("remote-connect-not-host-edge").is_some());
    assert!(!sheet.read_with(cx, |sheet, _| sheet.is_connecting()));
    assert!(neon_link(cx).is_none());
    press("enter", cx);
    assert!(not_host(cx).is_some(), "still the same value");
    type_text("x", cx);
    assert_eq!(not_host(cx), None);
    assert!(cx.debug_bounds("remote-connect-not-host").is_none());
}

/// Esc closes the sheet in one press, the completion list showing or not.
#[gpui::test]
fn esc_closes_the_sheet_over_its_list(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = window(dir.path(), cx);
    let sheet = sheet(&workbench, cx);
    type_text("ne", cx);
    assert!(cx.debug_bounds("remote-connect-hosts").is_some());
    press("escape", cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(modal(&workbench, cx), None);
}

#[gpui::test]
fn connecting_lines(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let served = Served::new(&[("a.txt", "\n")]);
    let (workbench, cx) = window(dir.path(), cx);
    askpass(dir.path(), cx);
    // On its own thread, reports each step of a first connect as ssh's
    // does, telling the test and waiting for it at each; asks for a
    // sign-in in the window; then connects to the served session.
    let (reached, at) = async_channel::unbounded::<&'static str>();
    let (go, going) = mpsc::channel::<()>();
    let going = Arc::new(Mutex::new(going));
    let answered = Arc::new(Mutex::new(None));
    let answer = answered.clone();
    cx.update(|_, cx| {
        served.dial(cx);
        dial_on_threads(cx);
        let connect = current_dialer(cx);
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                let hold = |what: &'static str| {
                    reached.send_blocking(what).unwrap();
                    going.lock().unwrap().recv().unwrap();
                };
                let step = |state: State| (dial.on_step)(ConnectStep::State(state));
                let fetch = |fetching: Fetching| {
                    (dial.on_step)(ConnectStep::Fetching {
                        version: "0.3.0".into(),
                        asset: Asset::LinuxX86_64,
                        fetching,
                    })
                };
                let pill = |state: PillState| (dial.on_state)(state);
                step(State::Connecting);
                hold("connecting");
                step(State::SigningIn {
                    prompt: "Password:".into(),
                });
                *answer.lock().unwrap() = Some(sign_in(&dial));
                step(State::Probing(Probe {
                    os: "Linux".into(),
                    arch: "x86_64".into(),
                    present: false,
                }));
                hold("checking");
                fetch(Fetching::Downloading {
                    received: 43,
                    total: Some(100),
                });
                pill(PillState::Installing { percent: Some(43) });
                hold("downloading");
                fetch(Fetching::Verifying);
                pill(PillState::Installing { percent: None });
                hold("verifying");
                step(State::Uploading {
                    sent: 60,
                    total: 100,
                });
                pill(PillState::Installing { percent: Some(60) });
                hold("installing");
                step(State::Starting);
                pill(PillState::Connecting);
                hold("starting");
                step(State::Connected);
                connect(dial)
            }),
        );
    });
    let sheet = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    let footnote = |cx: &mut VisualTestContext| cx.debug_bounds("remote-connect-footnote");
    let go_on = || go.send(()).unwrap();

    assert_eq!(wait(&at, cx), "connecting");
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    assert_eq!(status(&sheet, cx).as_deref(), Some("Connecting to neon…"));
    assert!(cx.debug_bounds("remote-connect-status").is_some());
    assert_eq!(bar_fill(cx), None);
    assert!(
        footnote(cx).is_none(),
        "not known to be a first connect yet"
    );
    go_on();

    // The prompt is up, in the window, over the sheet, which waits for it.
    when_prompted(&workbench, cx);
    assert_eq!(
        status(&sheet, cx).as_deref(),
        Some("Waiting for you to sign in to neon")
    );
    type_text("hunter2", cx);
    press("enter", cx);
    assert_eq!(wait(&at, cx), "checking");
    assert_eq!(*answered.lock().unwrap(), Some(Some("hunter2".into())));
    // The prompt gone, the sheet is back, and the server isn't on the
    // host: a first connect, with the footnote.
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    assert_eq!(status(&sheet, cx).as_deref(), Some("Checking neon…"));
    assert_eq!(bar_fill(cx), None);
    assert!(footnote(cx).is_some());
    // Its Learn more opens the documentation from the keyboard.
    sheet.update_in(cx, |sheet, window, cx| {
        window.focus(&sheet.learn_more_focus(), cx)
    });
    // Drawn focused, it clicks on Enter's release.
    draw(cx);
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    draw(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("https://tenmoku.dev/docs"));
    go_on();

    assert_eq!(wait(&at, cx), "downloading");
    assert_eq!(
        status(&sheet, cx).as_deref(),
        Some("Downloading tenmoku-server 0.3.0 for linux-x86_64… 43%")
    );
    let fill = bar_fill(cx).expect("the bar");
    assert!((fill - 0.43).abs() < 0.01, "{fill}");
    go_on();

    assert_eq!(wait(&at, cx), "verifying");
    assert_eq!(status(&sheet, cx).as_deref(), Some("Verifying…"));
    assert_eq!(bar_fill(cx), None);
    go_on();

    assert_eq!(wait(&at, cx), "installing");
    assert_eq!(
        status(&sheet, cx).as_deref(),
        Some("Installing on neon… 60%")
    );
    let fill = bar_fill(cx).expect("the bar");
    assert!((fill - 0.6).abs() < 0.01, "{fill}");
    go_on();

    assert_eq!(wait(&at, cx), "starting");
    assert_eq!(
        status(&sheet, cx).as_deref(),
        Some("Starting tenmoku-server…")
    );
    assert_eq!(bar_fill(cx), None);
    let footnote = sheet.read_with(cx, |sheet, cx| sheet.footnote_text(cx));
    assert_eq!(
        footnote.as_deref(),
        Some(
            "Tenmoku installs its server in ~/.cache/tenmoku-server on neon. It runs only while \
             you're connected."
        )
    );
    go_on();

    // Connected, the sheet goes on to the Folder step.
    let link = neon_link(cx).expect("the link");
    when(
        &link,
        |link, _| matches!(link.pill_state(), PillState::Connected { .. }),
        cx,
    );
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
    assert_eq!(status(&sheet, cx), None);
    // The connect went through the link's dial, once.
    assert_eq!(served.dials.lock().unwrap().len(), 1);
}

#[gpui::test]
fn esc_cancels_the_connect(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = window(dir.path(), cx);
    askpass(dir.path(), cx);
    let (waiting, cancelled) = cancel_waiting(false, cx);

    // Esc while the dial runs: it's cancelled, and the sheet closes with
    // the link, which no window uses.
    let first = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    wait(&waiting, cx);
    assert!(first.read_with(cx, |sheet, _| sheet.is_connecting()));
    let link = neon_link(cx).expect("the link");
    press("escape", cx);
    assert!(wait(&cancelled, cx), "the dial was cancelled");
    assert!(first.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(modal(&workbench, cx), None);
    assert!(neon_link(cx).is_none(), "the link has gone");
    assert_eq!(
        link.read_with(cx, |link, _| link.pill_state()),
        PillState::Disconnected
    );

    // Back while the dial runs: it's cancelled, and the sheet is back on
    // Host with the field as it was, and focused.
    let second = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    wait(&waiting, cx);
    second.update_in(cx, |sheet, window, cx| sheet.back(window, cx));
    assert!(wait(&cancelled, cx), "the dial was cancelled");
    assert!(!second.read_with(cx, |sheet, _| sheet.is_connecting()));
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    assert!(neon_link(cx).is_none(), "the link has gone");
    type_text("2", cx);
    assert_eq!(
        second.read_with(cx, |sheet, cx| sheet.host_text(cx)),
        "neon2"
    );
    press("escape", cx);

    // Esc on the dial's sign-in prompt cancels the connect and closes the
    // sheet too.
    let (waiting, cancelled) = cancel_waiting(true, cx);
    let third = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    when_prompted(&workbench, cx);
    press("escape", cx);
    wait(&waiting, cx);
    assert!(wait(&cancelled, cx), "the dial was cancelled");
    assert!(third.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(modal(&workbench, cx), None);
    assert!(neon_link(cx).is_none(), "the link has gone");

    // A sheet that joined a dial another started: its Esc cancels the dial
    // too, and the first sheet, its connect ended, is back on Host.
    let (waiting, cancelled) = cancel_waiting(false, cx);
    let fourth = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    wait(&waiting, cx);
    let (other, mut other_cx) = another_window(cx);
    let joined = sheet(&other, &mut other_cx);
    type_text("neon", &mut other_cx);
    press("enter", &mut other_cx);
    assert!(joined.read_with(&other_cx, |sheet, _| sheet.is_connecting()));
    press("escape", &mut other_cx);
    assert!(wait(&cancelled, cx), "the joined dial was cancelled");
    assert!(joined.read_with(&other_cx, |sheet, _| sheet.is_closed()));
    assert!(!fourth.read_with(cx, |sheet, _| sheet.is_connecting()));
    assert!(neon_link(cx).is_none(), "the link has gone");
}

/// A sheet opened while a link only sheets use waits to reconnect joins
/// the reconnect: the attempt runs at once, resuming the session, with its
/// sign-in in the first sheet's window; the sheet's Esc stops that attempt.
#[gpui::test]
fn a_sheet_joins_a_reconnect(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let served = Served::new(&[("a.txt", "\n")]);
    let (workbench, cx) = window(dir.path(), cx);
    askpass(dir.path(), cx);
    let daemon = cx.update(|_, cx| served.dial_daemon(cx));
    let first = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    let link = neon_link(cx).expect("the link");
    when(
        &link,
        |link, _| matches!(link.pill_state(), PillState::Connected { .. }),
        cx,
    );

    // The link drops: waiting for the first attempt.
    let (waiting, cancelled) = cancel_waiting(false, cx);
    daemon.cut();
    when(
        &link,
        |link, _| matches!(link.pill_state(), PillState::Reconnecting { .. }),
        cx,
    );
    assert!(!link.read_with(cx, |link, _| link.is_dialing()));

    let (other, mut other_cx) = another_window(cx);
    let second = sheet(&other, &mut other_cx);
    type_text("neon", &mut other_cx);
    press("enter", &mut other_cx);
    assert_eq!(
        wait(&waiting, &mut other_cx),
        Given {
            resume: true,
            sign_in: true,
        },
        "the attempt resumes the session, its prompts in a sheet's window"
    );
    assert!(second.read_with(&other_cx, |sheet, _| sheet.is_connecting()));

    press("escape", &mut other_cx);
    assert!(wait(&cancelled, cx), "the attempt was cancelled");
    assert!(second.read_with(&other_cx, |sheet, _| sheet.is_closed()));
    assert!(!first.read_with(cx, |sheet, _| sheet.is_connecting()));
    assert!(neon_link(cx).is_none(), "the link has gone");
}

/// A connect the sheet started is cancelled by its Esc though a remote
/// window uses the link, which stays for that window.
#[gpui::test]
fn the_sheets_connect_is_cancelled_beside_a_remote_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let served = Served::new(&[("a.txt", "\n")]);
    let (workbench, cx) = window(dir.path(), cx);
    // A window on neon, connected first, then disconnected from its pill:
    // its reads fail at once while the sheet's dial waits.
    cx.update(|_, cx| served.dial(cx));
    let location = super::remote_window::neon(Path::new(HOST_ROOT));
    let link = cx.update(|_, cx| crate::remote_window::connect_remote(&location, cx));
    draw(cx);
    cx.update(|_, cx| open_window(location, cx));
    draw(cx);
    link.update(cx, |link, cx| link.disconnect(cx));
    draw(cx);
    let (waiting, cancelled) = cancel_waiting(false, cx);

    cx.update(|window, _| window.activate_window());
    let sheet = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    wait(&waiting, cx);
    assert!(link.read_with(cx, |link, _| link.is_dialing()));
    press("escape", cx);
    assert!(wait(&cancelled, cx), "the sheet's dial was cancelled");
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(neon_link(cx), Some(link.clone()), "the window keeps it");
    assert!(!link.read_with(cx, |link, _| link.is_dialing()));
}

/// Two windows' sheets share the host's link: one closing leaves it for the
/// other, and the last closes it.
#[gpui::test]
fn two_sheets_share_a_link(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let served = Served::new(&[("a.txt", "\n")]);
    let (workbench, cx) = window(dir.path(), cx);
    cx.update(|_, cx| served.dial(cx));
    let first = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    let link = neon_link(cx).expect("the link");
    let connected = |cx: &mut VisualTestContext| {
        matches!(
            link.read_with(cx, |link, _| link.pill_state()),
            PillState::Connected { .. }
        )
    };
    assert!(connected(cx));

    let (other, mut other_cx) = another_window(cx);
    let second = sheet(&other, &mut other_cx);
    type_text("neon", &mut other_cx);
    press("enter", &mut other_cx);
    assert!(
        second.read_with(&other_cx, |sheet, _| sheet.is_on_folder()),
        "the link is connected: on to Folder"
    );
    assert_eq!(served.dials.lock().unwrap().len(), 1, "one connection");

    first.update_in(cx, |sheet, window, cx| sheet.close(window, cx));
    draw(cx);
    assert!(first.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(neon_link(cx), Some(link.clone()), "the other sheet uses it");
    assert!(connected(cx));
    second.update_in(&mut other_cx, |sheet, window, cx| sheet.close(window, cx));
    draw(&mut other_cx);
    assert!(neon_link(cx).is_none(), "the link has gone");
    assert_eq!(
        link.read_with(cx, |link, _| link.pill_state()),
        PillState::Disconnected
    );
}

/// A connect that fails shows its error; Back returns to Host with the field
/// focused, so the keyboard can change it and connect again.
#[gpui::test]
fn a_failed_connect_returns_to_the_focused_field(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = window(dir.path(), cx);
    let dials = Arc::new(Mutex::new(Vec::new()));
    let dialed = dials.clone();
    cx.update(|_, cx| {
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                dialed.lock().unwrap().push(dial.host.destination());
                Err(Failed {
                    error: ConnectError::Ssh {
                        host: dial.host.destination(),
                        line: "ssh: connect to host neon port 22: Connection refused".into(),
                    },
                    log: String::new(),
                })
            }),
        )
    });
    let sheet = sheet(&workbench, cx);
    type_text("neon", cx);
    press("enter", cx);
    assert!(!sheet.read_with(cx, |sheet, _| sheet.is_connecting()));
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    assert!(
        sheet
            .read_with(cx, |sheet, _| sheet.error_shown())
            .is_some()
    );
    sheet.update_in(cx, |sheet, window, cx| sheet.back(window, cx));
    draw(cx);
    type_text("2", cx);
    assert_eq!(
        sheet.read_with(cx, |sheet, cx| sheet.host_text(cx)),
        "neon2"
    );
    press("enter", cx);
    assert_eq!(*dials.lock().unwrap(), ["neon", "neon2"]);
}

/// A pasted `ssh://` location records its host, not the location, in the
/// typed history.
#[gpui::test]
fn a_pasted_location_records_its_host(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let served = Served::new(&[("a.txt", "\n")]);
    let (workbench, cx) = window(dir.path(), cx);
    cx.update(|_, cx| served.dial(cx));
    sheet(&workbench, cx);
    type_text("ssh://me@neon:2222/srv/app", cx);
    press("enter", cx);
    let typed = TypedHistory::load(&typed_file(dir.path()));
    assert_eq!(typed.hosts, ["me@neon:2222", "nebula"]);
}

/// Records made at once each keep theirs.
#[test]
fn typed_records_at_once_are_all_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("typed-hosts.txt");
    let threads: Vec<_> = (0..8)
        .map(|ix| {
            let path = path.clone();
            thread::spawn(move || record_typed_host(&path, &format!("host{ix}")).unwrap())
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let mut hosts = TypedHistory::load(&path).hosts;
    hosts.sort();
    let expected: Vec<String> = (0..8).map(|ix| format!("host{ix}")).collect();
    assert_eq!(hosts, expected);
}
