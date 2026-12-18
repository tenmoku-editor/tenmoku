//! The Open Remote sheet's Folder step and Open (design § 2.3;
//! design-system.md "The Open Remote sheet", Folder), over
//! [`Served`]'s session: the path field listing and completing from the
//! host, and Open using the window it's in when that's empty.

#![cfg(unix)]

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use fe_remote_client::{ConnectError, Failed};
use fe_test_support::{draw, press, type_text};
use gpui::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};

use super::{
    remote_connect::{cancel_waiting, local_window, wait, when},
    remote_window::{HOST_ROOT, Served, app, neon, open_window},
};
use crate::{
    Dial, PillState, Workbench,
    remote_connect::{ConnectSheet, PAUSE, open_connect_sheet},
    remote_window::{current_dialer, link_of},
};

/// Opens the sheet over `workbench`'s window, and connects to `host` as
/// typed, to the end of the connect.
fn connect(
    workbench: &Entity<Workbench>,
    host: &str,
    cx: &mut VisualTestContext,
) -> Entity<ConnectSheet> {
    let sheet = cx.update(|window, cx| open_connect_sheet(workbench, window, cx));
    draw(cx);
    type_text(host, cx);
    press("enter", cx);
    draw(cx);
    sheet
}

/// The path field: its text, and the part selected.
fn path(sheet: &Entity<ConnectSheet>, cx: &mut VisualTestContext) -> (String, String) {
    sheet.read_with(cx, |sheet, cx| sheet.path_shown(cx))
}

/// The rows: each name, and whether it's a choosable folder.
fn rows(sheet: &Entity<ConnectSheet>, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
    sheet.read_with(cx, |sheet, cx| sheet.folder_rows(cx))
}

fn row(name: &str, folder: bool) -> (String, bool) {
    (name.to_owned(), folder)
}

fn listings(sheet: &Entity<ConnectSheet>, cx: &mut VisualTestContext) -> usize {
    sheet.read_with(cx, |sheet, _| sheet.listings())
}

/// `rel` under [`HOST_ROOT`], as the field shows a folder: ending in `/`.
fn at(rel: &str) -> String {
    match rel {
        "" => format!("{HOST_ROOT}/"),
        rel => format!("{HOST_ROOT}/{rel}/"),
    }
}

/// Lets the typing pause.
fn pause(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(PAUSE);
    draw(cx);
}

fn neon_host() -> fe_host::HostId {
    fe_host::HostId::ssh("neon").unwrap()
}

/// `cx`'s window.
fn handle(cx: &mut VisualTestContext) -> AnyWindowHandle {
    cx.update(|window, _| window.window_handle())
}

/// Every window's handle.
fn windows(cx: &mut VisualTestContext) -> Vec<AnyWindowHandle> {
    cx.cx.update(|cx| cx.windows())
}

#[gpui::test]
fn folder_step_lists_and_completes(cx: &mut TestAppContext) {
    let served = Served::new(&[
        ("src/main.rs", "\n"),
        ("src/util/mod.rs", "\n"),
        ("docs/guide/a.md", "\n"),
        ("docs/api/b.md", "\n"),
        ("README.md", "\n"),
        (".git/HEAD", "\n"),
        (".env", "\n"),
    ]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = local_window(None, cx);
    let cx = &mut vcx;

    // A pasted ssh://host/path: Folder starts at its path, listed, its
    // folders first, then its files, not choosable; hidden ones hidden.
    let sheet = connect(&workbench, &format!("ssh://neon{HOST_ROOT}"), cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
    assert_eq!(path(&sheet, cx), (at(""), String::new()));
    assert_eq!(listings(&sheet, cx), 1);
    assert_eq!(
        rows(&sheet, cx),
        [row("docs", true), row("src", true), row("README.md", false)]
    );
    assert!(cx.debug_bounds("remote-connect-entries").is_some());

    // Typing narrows the rows at once; after the pause, the segment
    // completes inline, its untyped part selected, from the listing it
    // has: no request.
    type_text("s", cx);
    assert_eq!(rows(&sheet, cx), [row("src", true)]);
    assert_eq!(path(&sheet, cx).0, format!("{}s", at("")));
    pause(cx);
    assert_eq!(
        path(&sheet, cx),
        (format!("{}src", at("")), "rc".to_owned())
    );
    assert_eq!(listings(&sheet, cx), 1);
    // Tab takes it, and → enters it: one listing, of `src`.
    press("tab", cx);
    assert_eq!(path(&sheet, cx), (format!("{}src", at("")), String::new()));
    press("right", cx);
    assert_eq!(path(&sheet, cx).0, at("src"));
    assert_eq!(listings(&sheet, cx), 2);
    assert_eq!(rows(&sheet, cx), [row("util", true), row("main.rs", false)]);

    // Backspace on an empty segment goes up, its listing kept.
    press("backspace", cx);
    assert_eq!(path(&sheet, cx).0, at(""));
    assert_eq!(listings(&sheet, cx), 2);

    // A folder not listed yet: nothing is asked while typing; the pause
    // lists it, one request, and completes from it.
    type_text("docs/g", cx);
    assert_eq!(listings(&sheet, cx), 2);
    pause(cx);
    assert_eq!(listings(&sheet, cx), 3);
    assert_eq!(
        path(&sheet, cx),
        (format!("{}guide", at("docs")), "uide".to_owned())
    );
    // Tab completes, Tab again enters the one folder it names; ← on the
    // empty segment goes up.
    press("tab", cx);
    press("tab", cx);
    assert_eq!(path(&sheet, cx).0, at("docs/guide"));
    assert_eq!(listings(&sheet, cx), 4);
    assert_eq!(rows(&sheet, cx), [row("a.md", false)]);
    press("left", cx);
    assert_eq!(path(&sheet, cx).0, at("docs"));
    assert_eq!(rows(&sheet, cx), [row("api", true), row("guide", true)]);
    press("backspace", cx);

    // ↓ moves among the folders only, never onto a file; Enter enters the
    // selected one.
    assert_eq!(path(&sheet, cx).0, at(""));
    press("down down down", cx);
    assert_eq!(
        sheet
            .read_with(cx, |sheet, cx| sheet.selected_row(cx))
            .as_deref(),
        Some("src")
    );
    press("enter", cx);
    assert_eq!(path(&sheet, cx).0, at("src"));
    press("backspace", cx);

    // A `.` shows the hidden entries.
    type_text(".", cx);
    assert_eq!(rows(&sheet, cx), [row(".git", true), row(".env", false)]);

    // With no path pasted, Folder starts at the host's home folder.
    press("escape", cx);
    let sheet = connect(&workbench, "neon", cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
    let home = std::env::var("HOME")
        .ok()
        .filter(|home| home.starts_with('/'))
        .map_or_else(
            || "/".to_owned(),
            |home| format!("{}/", home.trim_end_matches('/')),
        );
    let shown = path(&sheet, cx).0;
    assert_eq!(shown.trim_end_matches('/'), home.trim_end_matches('/'));
    assert!(shown.ends_with('/'), "{shown}");
}

#[gpui::test]
fn open_uses_an_empty_window(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "\n"), ("README.md", "\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    let folder = tempfile::tempdir().unwrap();
    let (on_folder, mut folder_cx) = local_window(Some(folder.path().to_owned()), cx);
    let (empty, mut empty_cx) = local_window(None, cx);
    let empty_window = handle(&mut empty_cx);
    let dials = || served.dials.lock().unwrap().len();
    let pasted = |rel: &str| format!("ssh://neon{HOST_ROOT}{rel}");

    // Cancel with no window on the host closes the link.
    {
        let cx = &mut folder_cx;
        let sheet = connect(&on_folder, &pasted(""), cx);
        assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
        assert_eq!(dials(), 1);
        let cancel = cx
            .debug_bounds("remote-connect-cancel-label")
            .expect("Cancel");
        cx.simulate_click(cancel.center(), gpui::Modifiers::none());
        draw(cx);
        assert!(sheet.read_with(cx, |sheet, _| sheet.is_closed()));
        assert!(cx.update(|_, cx| link_of(&neon_host(), cx)).is_none());
    }

    // Open in an empty window: the remote window, on the same link with no
    // second connect, takes its place.
    let link = {
        let cx = &mut empty_cx;
        let sheet = connect(&empty, &pasted(""), cx);
        assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
        assert_eq!(dials(), 2);
        let link = sheet.read_with(cx, |sheet, _| sheet.link()).unwrap();
        // Not `press`, which would draw the window gone.
        cx.simulate_keystrokes("enter");
        link
    };
    let cx = &mut folder_cx;
    draw(cx);
    assert_eq!(*opened.borrow(), [neon(Path::new(HOST_ROOT))]);
    assert_eq!(dials(), 2, "one connect");
    let handles = windows(cx);
    assert!(
        !handles.contains(&empty_window),
        "the empty window gave its place"
    );
    assert_eq!(handles.len(), 2, "the folder's window and the remote one");
    assert_eq!(
        cx.update(|_, cx| link_of(&neon_host(), cx)),
        Some(link.clone())
    );
    assert!(matches!(
        link.read_with(cx, |link, _| link.pill_state()),
        PillState::Connected { .. }
    ));

    // Cancel with a window on the host leaves the link to it.
    let sheet = connect(&on_folder, &pasted("/src"), cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
    assert_eq!(path(&sheet, cx).0, format!("{HOST_ROOT}/src/"));
    press("escape", cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(
        cx.update(|_, cx| link_of(&neon_host(), cx)),
        Some(link.clone())
    );
    assert!(matches!(
        link.read_with(cx, |link, _| link.pill_state()),
        PillState::Connected { .. }
    ));

    // Open in a window on a folder: a new window, beside it.
    let sheet = connect(&on_folder, &pasted("/src"), cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
    press("enter", cx);
    draw(cx);
    assert_eq!(
        *opened.borrow(),
        [
            neon(Path::new(HOST_ROOT)),
            neon(&Path::new(HOST_ROOT).join("src"))
        ]
    );
    assert_eq!(windows(cx).len(), 3, "the folder's window stays");
    let here = handle(cx);
    assert!(windows(cx).contains(&here));
    assert_eq!(dials(), 2, "still one connect");
}

/// T553 F1: two sheets on one link both show its failed connect; one's
/// Retry clears the other's error while it's under way, and once it
/// connects both go on to Folder.
#[gpui::test]
fn a_retry_elsewhere_clears_the_error(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    let down = Arc::new(AtomicBool::new(true));
    cx.update(|cx| {
        served.dial(cx);
        let connect = current_dialer(cx);
        let refused = down.clone();
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                if refused.load(Ordering::SeqCst) {
                    return Err(Failed {
                        error: ConnectError::Ssh {
                            host: "neon".into(),
                            line: "ssh: connect to host neon port 22: Connection refused".into(),
                        },
                        log: String::new(),
                    });
                }
                connect(dial)
            }),
        );
    });
    let (first, mut first_cx) = local_window(None, cx);
    let (second, mut second_cx) = local_window(None, cx);
    let a = connect(&first, "neon", &mut first_cx);
    let b = connect(&second, "neon", &mut second_cx);
    let error = |sheet: &Entity<ConnectSheet>, cx: &mut VisualTestContext| {
        sheet.read_with(cx, |sheet, _| sheet.error_shown().is_some())
    };
    draw(&mut first_cx);
    assert!(error(&a, &mut first_cx));
    assert!(error(&b, &mut second_cx));

    // The first's Retry: the second's error goes as the dial starts.
    down.store(false, Ordering::SeqCst);
    let window = handle(&mut first_cx);
    first_cx
        .cx
        .dispatch_keystroke(window, gpui::Keystroke::parse("enter").unwrap());
    assert!(!error(&b, &mut second_cx), "the retry is under way");
    assert!(b.read_with(&second_cx, |sheet, _| sheet.is_connecting()));

    draw(&mut first_cx);
    draw(&mut second_cx);
    assert!(a.read_with(&first_cx, |sheet, _| sheet.is_on_folder()));
    assert!(b.read_with(&second_cx, |sheet, _| sheet.is_on_folder()));
    assert!(!error(&b, &mut second_cx));
}

/// The rows are kiln-ui's list: a click selects a folder and leaves the
/// typing to the field; a double click enters a folder, and does nothing
/// on a file.
#[gpui::test]
fn a_double_click_enters_a_folder(cx: &mut TestAppContext) {
    let served = Served::new(&[
        ("src/main.rs", "\n"),
        ("docs/a.md", "\n"),
        ("README.md", "\n"),
    ]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = local_window(None, cx);
    let cx = &mut vcx;
    let sheet = connect(&workbench, &format!("ssh://neon{HOST_ROOT}"), cx);
    let center = |name: &str, cx: &mut VisualTestContext| {
        let selector = crate::remote_connect::entry_selector(name);
        cx.debug_bounds(Box::leak(selector.into_boxed_str()))
            .unwrap_or_else(|| panic!("{name}'s row"))
            .center()
    };
    let double_click = |at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext| {
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                modifiers: gpui::Modifiers::none(),
                button: gpui::MouseButton::Left,
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position: at,
                modifiers: gpui::Modifiers::none(),
                button: gpui::MouseButton::Left,
                click_count,
            });
        }
        draw(cx);
    };

    let docs = center("docs", cx);
    cx.simulate_click(docs, gpui::Modifiers::none());
    draw(cx);
    assert_eq!(
        sheet
            .read_with(cx, |sheet, cx| sheet.selected_row(cx))
            .as_deref(),
        Some("docs")
    );
    // The field still has the keys.
    type_text("s", cx);
    assert_eq!(path(&sheet, cx).0, format!("{}s", at("")));
    press("backspace", cx);

    let readme = center("README.md", cx);
    double_click(readme, cx);
    assert_eq!(path(&sheet, cx).0, at(""));
    let src = center("src", cx);
    double_click(src, cx);
    assert_eq!(path(&sheet, cx).0, at("src"));
    assert_eq!(rows(&sheet, cx), [row("main.rs", false)]);
}

/// Going among folders while their listings are out asks the host for
/// each once, and each lands for when the field is back on it.
#[gpui::test]
fn listings_out_are_asked_once_each(cx: &mut TestAppContext) {
    let served = Served::new(&[("docs/a.md", "\n"), ("src/b.rs", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = local_window(None, cx);
    let cx = &mut vcx;
    let sheet = connect(&workbench, &format!("ssh://neon{HOST_ROOT}"), cx);
    assert_eq!(listings(&sheet, cx), 1);
    assert_eq!(rows(&sheet, cx), [row("docs", true), row("src", true)]);

    // Into docs, up, into src, up, into docs again: none has landed.
    let window = handle(cx);
    for key in [
        "down",
        "right",
        "backspace",
        "down",
        "down",
        "right",
        "backspace",
        "down",
        "right",
    ] {
        (cx.cx).dispatch_keystroke(window, gpui::Keystroke::parse(key).unwrap());
    }
    assert_eq!(path(&sheet, cx).0, at("docs"));
    assert_eq!(listings(&sheet, cx), 3, "docs and src, once each");
    assert!(rows(&sheet, cx).is_empty(), "not landed yet");

    draw(cx);
    assert_eq!(listings(&sheet, cx), 3);
    assert_eq!(rows(&sheet, cx), [row("a.md", false)]);
    press("backspace", cx);
    press("down down right", cx);
    assert_eq!(path(&sheet, cx).0, at("src"));
    assert_eq!(rows(&sheet, cx), [row("b.rs", false)]);
    assert_eq!(listings(&sheet, cx), 3, "src's landed while away");
}

/// Open takes the field's path as it is: a folder whose name ends in a
/// space opens as that folder.
#[gpui::test]
fn open_keeps_a_trailing_space(cx: &mut TestAppContext) {
    let served = Served::new(&[("notes /a.md", "\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    let folder = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = local_window(Some(folder.path().to_owned()), cx);
    let cx = &mut vcx;
    let sheet = connect(&workbench, &format!("ssh://neon{HOST_ROOT}"), cx);
    type_text("n", cx);
    pause(cx);
    assert_eq!(
        path(&sheet, cx),
        (format!("{}notes ", at("")), "otes ".to_owned())
    );
    press("enter", cx);
    draw(cx);
    let notes = format!("{HOST_ROOT}/notes ");
    let notes = fe_host::ProjectLocation::Remote {
        host: neon_host(),
        path: fe_host::RemotePath::new(notes.as_bytes()).unwrap(),
    };
    assert_eq!(*opened.borrow(), [notes]);
}

/// A deleting key that deletes nothing (Delete at the end, Cut with
/// nothing selected) doesn't stop the typing after it completing; one
/// that deletes does.
#[gpui::test]
fn a_delete_of_nothing_still_completes(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "\n"), ("README.md", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = local_window(None, cx);
    let cx = &mut vcx;
    let sheet = connect(&workbench, &format!("ssh://neon{HOST_ROOT}"), cx);
    let completed = (format!("{}src", at("")), "rc".to_owned());

    press("delete", cx);
    type_text("s", cx);
    pause(cx);
    assert_eq!(path(&sheet, cx), completed);

    // Backspace deletes the completion: the pause doesn't bring it back.
    press("backspace", cx);
    pause(cx);
    assert_eq!(path(&sheet, cx), (format!("{}s", at("")), String::new()));

    press("backspace secondary-x", cx);
    type_text("s", cx);
    pause(cx);
    assert_eq!(path(&sheet, cx), completed);
}

/// Open of a folder a window is already on, from an empty window: that
/// window comes up, and the empty one goes, as it would for a new one.
#[gpui::test]
fn open_on_an_open_folder_takes_the_empty_window_too(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    let (first, mut first_cx) = local_window(None, cx);
    let (second, mut second_cx) = local_window(None, cx);
    let pasted = format!("ssh://neon{HOST_ROOT}");

    let sheet = connect(&first, &pasted, &mut first_cx);
    assert!(sheet.read_with(&first_cx, |sheet, _| sheet.is_on_folder()));
    first_cx.simulate_keystrokes("enter");
    let cx = &mut second_cx;
    draw(cx);
    assert_eq!(*opened.borrow(), [neon(Path::new(HOST_ROOT))]);
    assert_eq!(windows(cx).len(), 2, "the remote window and the second");

    let second_window = handle(cx);
    let sheet = connect(&second, &pasted, cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_on_folder()));
    cx.simulate_keystrokes("enter");
    cx.cx.run_until_parked();
    assert_eq!(opened.borrow().len(), 1, "the window on it came up");
    let handles = cx.cx.update(|cx| cx.windows());
    assert!(!handles.contains(&second_window), "the empty window went");
    assert_eq!(handles.len(), 1, "only the remote window");
}

/// Leaving Folder while the link reconnects for a remote window, by Back
/// or by Esc, leaves the reconnect to that window: only Connecting's own
/// connect is cancelled.
#[gpui::test]
fn leaving_folder_leaves_a_reconnect_to_its_window(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    let (first, mut first_cx) = local_window(None, cx);
    let (second, mut second_cx) = local_window(None, cx);
    let daemon = first_cx.update(|_, cx| served.dial_daemon(cx));
    let location = neon(Path::new(HOST_ROOT));
    let link = first_cx.update(|_, cx| crate::remote_window::connect_remote(&location, cx));
    let connected = |link: &crate::remote_window::RemoteLink, _: &gpui::App| {
        matches!(link.pill_state(), PillState::Connected { .. })
    };
    when(&link, connected, &mut first_cx);
    first_cx.update(|_, cx| open_window(location, cx));
    draw(&mut first_cx);

    let a = connect(&first, "neon", &mut first_cx);
    let b = connect(&second, "neon", &mut second_cx);
    assert!(a.read_with(&first_cx, |sheet, _| sheet.is_on_folder()));
    assert!(b.read_with(&second_cx, |sheet, _| sheet.is_on_folder()));

    // The link drops, and its reconnect dials, held.
    let (waiting, cancelled) = cancel_waiting(false, &mut first_cx);
    daemon.cut();
    when(
        &link,
        |link, _| matches!(link.pill_state(), PillState::Reconnecting { .. }),
        &mut first_cx,
    );
    link.update(&mut first_cx, |link, cx| link.reconnect_now(cx));
    wait(&waiting, &mut first_cx);
    assert!(link.read_with(&first_cx, |link, _| link.is_dialing()));
    assert!(a.read_with(&first_cx, |sheet, _| sheet.is_on_folder()));

    // Back from Folder: the reconnect goes on.
    a.update_in(&mut first_cx, |sheet, window, cx| sheet.back(window, cx));
    draw(&mut first_cx);
    assert!(!a.read_with(&first_cx, |sheet, _| sheet.is_on_folder()));
    assert!(link.read_with(&first_cx, |link, _| link.is_dialing()));
    assert!(cancelled.try_recv().is_err(), "not cancelled by Back");

    // Esc on the other sheet's Folder: the same.
    press("escape", &mut second_cx);
    assert!(b.read_with(&second_cx, |sheet, _| sheet.is_closed()));
    assert!(link.read_with(&second_cx, |link, _| link.is_dialing()));
    assert!(cancelled.try_recv().is_err(), "not cancelled by Esc");
    assert_eq!(
        second_cx.update(|_, cx| crate::remote_window::link_of(&neon_host(), cx)),
        Some(link.clone()),
        "the window keeps it"
    );

    // The window's own Disconnect is what ends it.
    link.update(&mut first_cx, |link, cx| link.disconnect(cx));
    assert!(wait(&cancelled, &mut first_cx));
}

/// A completion is an edit undo takes back, timed or by Tab, the typing
/// before it still undoable; the pause after an undo doesn't complete
/// it again.
#[gpui::test]
fn undo_takes_back_a_completion(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "\n"), ("README.md", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = local_window(None, cx);
    let cx = &mut vcx;
    let sheet = connect(&workbench, &format!("ssh://neon{HOST_ROOT}"), cx);
    let typed = format!("{}s", at(""));

    type_text("s", cx);
    pause(cx);
    assert_eq!(
        path(&sheet, cx),
        (format!("{}src", at("")), "rc".to_owned())
    );
    press("secondary-z", cx);
    assert_eq!(path(&sheet, cx).0, typed);
    pause(cx);
    assert_eq!(path(&sheet, cx).0, typed, "the pause doesn't redo it");
    press("secondary-z", cx);
    assert_eq!(path(&sheet, cx).0, at(""), "the typing undoes too");

    type_text("s", cx);
    press("tab", cx);
    assert_eq!(path(&sheet, cx), (format!("{}src", at("")), String::new()));
    press("secondary-z", cx);
    assert_eq!(path(&sheet, cx).0, typed);
    pause(cx);
    assert_eq!(path(&sheet, cx).0, typed);
}
