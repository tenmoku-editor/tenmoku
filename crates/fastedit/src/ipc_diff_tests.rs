//! A request's `diff` on the wire (`tenmoku --diff`), and a request without
//! one as an older server reads it.

use std::path::PathBuf;

use super::*;

pub(super) fn request(diff: Option<[PathBuf; 2]>) -> Request {
    Request {
        targets: Vec::new(),
        new_window: true,
        wait: true,
        cwd: "/work".into(),
        diff,
    }
}

#[test]
fn a_request_with_diff_round_trips() {
    let sent = request(Some(["/a b/left.txt".into(), "/right.txt".into()]));
    let line = sent.to_line();
    assert!(!line.contains('\n'), "one line: {line}");
    assert_eq!(Request::from_line(&line).unwrap(), sent);
    let json: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        json["diff"],
        serde_json::json!(["/a b/left.txt", "/right.txt"])
    );
    assert_eq!(json["targets"], serde_json::json!([]));
}

#[test]
fn a_request_without_diff_parses_as_before() {
    let sent = request(None);
    let line = sent.to_line();
    let json: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert!(json.get("diff").is_none(), "left out: {line}");
    assert_eq!(Request::from_line(&line).unwrap(), sent);

    // What a client from before `--diff` sends.
    let old = r#"{"targets":[{"path":"/a.rs","line":2,"col":null}],"new_window":false,"wait":false,"cwd":"/w"}"#;
    let parsed = Request::from_line(old).unwrap();
    assert_eq!(parsed.diff, None);
    assert_eq!(parsed.targets.len(), 1);
}

/// A server too old for `diff` answers `ok` without saying it took it: the
/// client doesn't count that as handed over. One that knows it says so.
#[cfg(unix)]
#[test]
fn a_reply_without_diff_is_a_request_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_path(dir.path());
    secure_dir(&socket).unwrap();
    let diff = request(Some(["/a.txt".into(), "/b.txt".into()]));
    let diff = Request {
        wait: false,
        ..diff
    };
    for (reply, taken) in [
        (r#"{"ok":true}"#, false),
        (r#"{"ok":true,"diff":true}"#, true),
    ] {
        let listener = bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_line(&mut stream, Instant::now() + REQUEST_WAIT).unwrap();
            write_line(&mut stream, reply).unwrap();
        });
        let handed = hand_over(&socket, &diff);
        server.join().unwrap();
        match handed {
            Handed::Taken => assert!(taken, "{reply}"),
            Handed::Failed(_) => assert!(!taken, "{reply}"),
            _ => panic!("{reply}: neither taken nor refused"),
        }
    }

    // This build's server says so as it takes one.
    let (stream, mut client) = UnixStream::pair().unwrap();
    Handoff {
        request: diff,
        stream,
    }
    .answer();
    let said = read_line(&mut client, Instant::now() + REQUEST_WAIT).unwrap();
    assert_eq!(said, r#"{"ok":true,"diff":true}"#);
}

/// What a server does with a request's `diff`: the compare opens in the
/// window on the right file's folder, as `tenmoku <right>` would open it,
/// and once only, however often it's asked for.
#[gpui::test]
fn a_diff_opens_its_compare_in_the_right_files_window(cx: &mut gpui::TestAppContext) {
    use fe_gpui::{EditorSettings, EditorTheme};
    use fe_workbench::Launch;

    let elsewhere = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let left = dunce::canonicalize(elsewhere.path()).unwrap().join("a.txt");
    let right = root.join("b.txt");
    std::fs::write(&left, "one\ntwo\n").unwrap();
    std::fs::write(&right, "one\nTWO\n").unwrap();
    // The windows' file watchers are real threads.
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

    let compares = |window: WindowHandle<Workbench>, cx: &mut gpui::TestAppContext| {
        let count = |workbench: &Workbench, cx: &App| {
            let panes = workbench.pane_group(cx).panes();
            (panes.into_iter())
                .flat_map(|pane| pane.read(cx).tabs().to_vec())
                .filter(|tab| tab.item().downcast_ref::<fe_gpui::DiffView>().is_some())
                .count()
        };
        window.read_with(cx, count).unwrap()
    };
    let has = |window: WindowHandle<Workbench>, cx: &mut gpui::TestAppContext| {
        let (left, right) = (left.clone(), right.clone());
        let has = move |workbench: &Workbench, cx: &App| workbench.has_compare(&left, &right, cx);
        window.read_with(cx, has).unwrap()
    };
    let no_window = |_: Option<PathBuf>, _: &mut App| -> Option<WindowHandle<Workbench>> {
        panic!("no new window: one is on the right file's folder")
    };
    for _ in 0..2 {
        let sent = Request {
            new_window: false,
            ..request(Some([left.clone(), right.clone()]))
        };
        cx.update(|cx| route(sent, cx, no_window)).detach();
        cx.run_until_parked();
        assert!(has(window, cx), "the compare is in the right file's window");
        assert_eq!(compares(window, cx), 1, "one tab, however often asked");
        assert_eq!(compares(other, cx), 0);
    }
}

/// A local diff skips a remote window rooted at the same path as the right
/// file's folder, which would refuse it, and opens a local window there
/// (T2321 review F9).
#[gpui::test]
fn a_diff_skips_a_remote_window_on_the_same_path(cx: &mut gpui::TestAppContext) {
    use fe_config::recent::ProjectLocation;
    use fe_gpui::{EditorSettings, EditorTheme};
    use fe_workbench::Launch;
    use gpui::AppContext as _;
    use std::{cell::RefCell, rc::Rc};

    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (left, right) = (root.join("a.txt"), root.join("b.txt"));
    std::fs::write(&left, "one\n").unwrap();
    std::fs::write(&right, "ONE\n").unwrap();
    // The windows' file watchers are real threads.
    cx.executor().allow_parking();
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
    });
    let posix = root.to_string_lossy().replace('\\', "/");
    let posix = posix.strip_prefix('/').unwrap_or(&posix).to_owned();
    let location = ProjectLocation::parse(&format!("ssh://neon/{posix}")).unwrap();
    let remote_root = Some(root.clone());
    let remote = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let launch = Launch {
            root: remote_root,
            file: None,
        };
        let hosts = fe_workbench::local_hosts();
        let settings = EditorSettings::default();
        Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
    });
    cx.run_until_parked();

    let opened: Rc<RefCell<Vec<WindowHandle<Workbench>>>> = Rc::default();
    let opener = {
        let opened = opened.clone();
        move |root: Option<PathBuf>, cx: &mut App| {
            let window = cx
                .open_window(Default::default(), |window, cx| {
                    cx.new(|cx| {
                        let theme = EditorTheme::default_dark(cx);
                        let launch = Launch { root, file: None };
                        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
                    })
                })
                .ok()?;
            opened.borrow_mut().push(window);
            Some(window)
        }
    };
    let sent = Request {
        new_window: false,
        ..request(Some([left.clone(), right.clone()]))
    };
    cx.update(|cx| route(sent, cx, opener)).detach();
    cx.run_until_parked();

    let opened = opened.borrow().clone();
    assert_eq!(opened.len(), 1, "a local window is opened");
    let has = |window: WindowHandle<Workbench>, cx: &mut gpui::TestAppContext| {
        let (left, right) = (left.clone(), right.clone());
        let has = move |workbench: &Workbench, cx: &App| workbench.has_compare(&left, &right, cx);
        window.read_with(cx, has).unwrap()
    };
    assert!(has(opened[0], cx), "the compare is in the local window");
    assert!(!has(remote, cx));
}
