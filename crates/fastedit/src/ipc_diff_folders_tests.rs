//! What a server does with a request's `diff` of two folders.

use std::path::PathBuf;

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use gpui::Focusable as _;

use super::diff_tests::request;
use super::*;

/// A folder pair held for `--wait` is told it's taken as a diff.
#[cfg(unix)]
#[test]
fn a_folder_diff_wait_is_told_diff() {
    use std::io::Read as _;
    let (stream, mut client) = std::os::unix::net::UnixStream::pair().unwrap();
    let pair = [PathBuf::from("/l"), PathBuf::from("/r")];
    let handoff = Handoff {
        request: request(Some(pair)),
        stream,
    };
    let waiter = handoff.hold();
    drop(waiter);
    let mut said = String::new();
    client.read_to_string(&mut said).unwrap();
    assert_eq!(said, "{\"ok\":true,\"diff\":true}\n");
}

/// The compare opens in the window whose root holds the right folder, as a
/// launch would, not in a new window rooted at that folder; with no such
/// window, a new one opens on its parent.
#[gpui::test]
fn a_running_instance_opens_the_folder_compare(cx: &mut gpui::TestAppContext) {
    use fe_gpui::{EditorSettings, EditorTheme};
    use fe_workbench::Launch;
    use gpui::AppContext as _;

    let elsewhere = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let left = dunce::canonicalize(elsewhere.path()).unwrap().join("l");
    let right = root.join("r");
    for (folder, text) in [(&left, "one\n"), (&right, "ONE\n")] {
        std::fs::create_dir(folder).unwrap();
        std::fs::write(folder.join("a.txt"), text).unwrap();
    }
    cx.executor().allow_parking();
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
    });
    let open_on = |root: Option<PathBuf>, cx: &mut gpui::TestAppContext| {
        cx.add_window(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            let launch = Launch { root, file: None };
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        })
    };
    let other = open_on(Some(dunce::canonicalize(elsewhere.path()).unwrap()), cx);
    let window = open_on(Some(root.clone()), cx);
    cx.run_until_parked();

    let has = |window: WindowHandle<Workbench>, cx: &mut gpui::TestAppContext| {
        let (left, right) = (left.clone(), right.clone());
        let has = move |workbench: &Workbench, cx: &App| workbench.has_compare(&left, &right, cx);
        window.read_with(cx, has).unwrap()
    };
    let no_window = |_: Option<PathBuf>, _: &mut App| -> Option<WindowHandle<Workbench>> {
        panic!("no new window: one's root holds the right folder")
    };
    // As a plain request: no new window, and the compare is in one tab that
    // `--wait` watches through `has_compare` ([`crate::wait`]).
    let sent = Request {
        new_window: false,
        wait: true,
        ..request(Some([left.clone(), right.clone()]))
    };
    cx.update(|cx| route(sent, cx, no_window)).detach();
    cx.run_until_parked();
    assert!(
        has(window, cx),
        "the compare is in the right folder's window"
    );
    assert!(!has(other, cx));

    // Closing the compare tab ends the wait.
    window
        .update(cx, |workbench, window, cx| {
            window.focus(&workbench.focus_handle(cx), cx)
        })
        .unwrap();
    let close = RunCommand(
        Invocation::of("workbench.close_tab")
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    window
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(close), cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!has(window, cx), "closing the tab ends the compare");

    // No window holds it: a new one on the right folder's parent.
    let lonely = tempfile::tempdir().unwrap();
    let lonely = dunce::canonicalize(lonely.path()).unwrap();
    let (far_left, far_right) = (lonely.join("l"), lonely.join("r"));
    std::fs::create_dir(&far_left).unwrap();
    std::fs::create_dir(&far_right).unwrap();
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = opened.clone();
    let opener = move |root: Option<PathBuf>, cx: &mut App| {
        seen.borrow_mut().push(root.clone());
        let launch = fe_workbench::Launch { root, file: None };
        let window = cx
            .open_window(Default::default(), |window, cx| {
                let theme = fe_gpui::EditorTheme::default_dark(cx);
                let settings = fe_gpui::EditorSettings::default();
                cx.new(|cx| Workbench::new(launch, theme, settings, window, cx))
            })
            .ok()?;
        Some(window)
    };
    let sent = Request {
        new_window: false,
        ..request(Some([far_left, far_right]))
    };
    cx.update(|cx| route(sent, cx, opener)).detach();
    cx.run_until_parked();
    assert_eq!(*opened.borrow(), vec![Some(lonely)]);
}
