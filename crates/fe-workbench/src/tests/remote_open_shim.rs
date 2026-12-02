//! A remote terminal's `tenmoku file.rs` (D § 6; T2064): its files open in
//! the window the terminal is in, and `--wait` returns once their tabs have
//! closed.
//!
//! The session is served in this process, of a real folder at its own path:
//! a tab's file is read here as on the host (T2260 has it read there). A
//! terminal of the window's says what its environment names, and the
//! command runs with that on a thread ([`tenmoku_server::shim`]), where its
//! own tests run it in a shell.

#![cfg(unix)]

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    io::{self, Write as _},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
};

use fe_config::recent::ProjectLocation;
use fe_host::{DirEntry, DiskStamp, FsHost, PtySize, Stat, WriteError, WriteExpect};
use fe_project::LocalTreeFs;
use fe_remote_client::Connection;
use fe_remote_proto::{
    Config as MuxConfig, ControlOp, Kind, Location, Mux, OpenFile, OpenFiles, PathBytes, chan,
    encode,
};
use gpui::{Entity, TestAppContext, VisualTestContext};
use tenmoku_server::{ShimConfig, shim};

use super::remote_window::{app, choose, connect, neon, window_on};
use crate::{
    PillAction, Workbench,
    remote_window::RemoteLink,
    terminal_panel::terminal_tabs_tests::{draw, until},
};

/// A host, and the app with windows on it.
struct Session {
    /// The host's folder: `one` and `two` are projects in it.
    root: PathBuf,
    _tmp: tempfile::TempDir,
    /// The remote windows the app opened itself.
    opened: Rc<RefCell<Vec<ProjectLocation>>>,
}

impl Session {
    fn new(cx: &mut TestAppContext) -> Session {
        Session::with_fs(Arc::new(LocalTreeFs::new()), cx)
    }

    /// One whose host's files are `fs`'s.
    fn with_fs(fs: Arc<dyn FsHost>, cx: &mut TestAppContext) -> Session {
        // A socket's path must be short.
        let tmp = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        for project in ["one", "two"] {
            fs::create_dir(root.join(project)).unwrap();
            fs::write(root.join(project).join("a.rs"), "a\nbb\nccc\n").unwrap();
            fs::write(root.join(project).join("b.rs"), "b\n").unwrap();
        }
        let opened = app(cx);
        let shim = ShimConfig {
            exe: "/nowhere/tenmoku-server".into(),
            dir: root.join("d"),
        };
        cx.update(|cx| {
            crate::set_dialer(
                cx,
                Arc::new(move |_| {
                    let hosts = tenmoku_server::Hosts {
                        fs: fs.clone(),
                        ..tenmoku_server::Hosts::local()
                    };
                    let config = tenmoku_server::Config {
                        shim: Some(shim.clone()),
                        hosts: Arc::new(move || hosts.clone()),
                        ..Default::default()
                    };
                    Ok(session(config))
                }),
            );
        });
        Session {
            root,
            _tmp: tmp,
            opened,
        }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    /// A window on the project `rel`.
    fn window(&self, rel: &str, cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
        window_on(&neon(&self.at(rel)), cx)
    }

    /// What a terminal of `workbench`'s runs the command with, in the
    /// project `rel`.
    fn caller(
        &self,
        workbench: &Entity<Workbench>,
        rel: &str,
        cx: &mut VisualTestContext,
    ) -> shim::Caller {
        let said = self.at("said");
        let script = format!(
            "printf '%s\\n%s\\n' \"${socket}\" \"${window}\" > {said}.new; mv {said}.new {said}",
            socket = shim::SOCKET_ENV,
            window = fe_remote_proto::WINDOW_ENV,
            said = said.display(),
        );
        let size = PtySize {
            rows: 24,
            cols: 80,
            cell_width: 8,
            cell_height: 16,
        };
        let pty = workbench.read_with(cx, |workbench, _| workbench.hosts.pty.clone());
        let _pty = pty
            .open(
                Some(("/bin/sh".into(), vec!["-c".into(), script])),
                &self.at(rel),
                HashMap::new(),
                size,
            )
            .unwrap();
        until(cx, "the terminal's environment", |_| said.exists());
        let text = fs::read_to_string(&said).unwrap();
        fs::remove_file(&said).unwrap();
        let mut lines = text.lines();
        shim::Caller {
            socket: lines.next().unwrap().into(),
            window: lines.next().unwrap().parse().ok(),
            cwd: self.at(rel),
        }
    }
}

/// A connection to a session served in this process.
fn session(config: tenmoku_server::Config) -> Connection {
    let (client, server) = UnixStream::pair().unwrap();
    let server = tenmoku_server::socket_link(server).unwrap();
    thread::spawn(move || tenmoku_server::serve(server, config));
    let link = tenmoku_server::socket_link(client).unwrap();
    let mux = MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "neon".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let (mux, welcome) = Mux::client(link, mux, location, None).unwrap();
    Connection::over(mux, welcome)
}

/// `tenmoku args…`, run as `caller`.
fn tenmoku(caller: &shim::Caller, args: &[&str]) -> JoinHandle<Result<(), String>> {
    let Ok(shim::Cli::Open { files, wait }) = shim::parse(args.iter().map(Into::into), &caller.cwd)
    else {
        panic!("{args:?} doesn't parse");
    };
    let caller = caller.clone();
    thread::spawn(move || shim::open(&caller, files, wait))
}

/// `tenmoku --wait` of `path`, as far as its request: the command's end of
/// its socket, which closes when it's killed.
fn ask(caller: &shim::Caller, path: &Path) -> UnixStream {
    let request = ControlOp::OpenFiles(OpenFiles {
        window: caller.window,
        files: vec![OpenFile {
            path: PathBytes::from(path),
            folder: false,
            line: None,
            column: None,
        }],
        wait: true,
    });
    let frame = encode(Kind::Request, chan::CONTROL, 0, &request).unwrap();
    let mut socket = UnixStream::connect(&caller.socket).unwrap();
    socket.write_all(&frame).unwrap();
    socket
}

/// Waits for the command, and gives how it went.
fn finished(
    command: JoinHandle<Result<(), String>>,
    cx: &mut VisualTestContext,
) -> Result<(), String> {
    until(cx, "the command to return", |_| command.is_finished());
    command.join().unwrap()
}

/// How many of the host's requests are unanswered.
fn unanswered(link: &Entity<RemoteLink>, cx: &VisualTestContext) -> usize {
    link.read_with(cx, |link, _| link.unanswered_opens())
}

/// The paths of the window's tabs.
fn tabs(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<PathBuf> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.pane().read(cx).tabs().iter())
            .filter_map(|tab| tab.path.clone())
            .collect()
    })
}

fn until_tabs(workbench: &Entity<Workbench>, paths: &[PathBuf], cx: &mut VisualTestContext) {
    until(cx, "the tabs", |cx| tabs(workbench, cx) == paths);
}

fn close_active(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.close_active(window, cx)));
    draw(cx);
}

#[gpui::test]
fn files_open_in_the_terminals_own_window_in_order_at_their_places(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let (two, mut cx_two) = s.window("two", cx);
    // The other window is the active one, and has the file's folder.
    let caller = s.caller(&one, "two", &mut cx_one);
    let command = tenmoku(&caller, &["b.rs", "new.rs", "a.rs:3:2"]);
    assert_eq!(finished(command, &mut cx_one), Ok(()));

    let expected = ["two/b.rs", "two/new.rs", "two/a.rs"].map(|rel| s.at(rel));
    assert_eq!(tabs(&one, &mut cx_one), expected);
    assert_eq!(tabs(&two, &mut cx_two), [] as [PathBuf; 0]);
    let caret = one.read_with(&cx_one, |one, cx| {
        let editor = one.active_editor(cx).unwrap().read(cx);
        let model = editor.model();
        let head = model.primary_selection().head();
        model.snapshot().text().offset_to_point(head)
    });
    assert_eq!((caret.row, caret.column), (2, 1));
    assert!(
        cx_one.update(|window, _| window.is_window_active()),
        "its window comes up"
    );
}

#[gpui::test]
fn a_window_the_session_hasnt_falls_to_the_one_on_the_nearest_folder(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let (two, mut cx_two) = s.window("two", cx);
    let caller = shim::Caller {
        window: Some(u64::MAX),
        ..s.caller(&one, "two", &mut cx_one)
    };
    assert_eq!(finished(tenmoku(&caller, &["a.rs"]), &mut cx_two), Ok(()));
    assert_eq!(tabs(&two, &mut cx_two), [s.at("two/a.rs")]);
    assert_eq!(tabs(&one, &mut cx_one), [] as [PathBuf; 0]);
}

#[gpui::test]
fn a_folder_opens_in_a_window_of_its_own(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    assert_eq!(finished(tenmoku(&caller, &["../two"]), &mut cx_one), Ok(()));
    assert_eq!(*s.opened.borrow(), [neon(&s.at("two"))]);
    assert_eq!(tabs(&one, &mut cx_one), [] as [PathBuf; 0]);
}

#[gpui::test]
fn wait_returns_once_every_files_tab_has_closed(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    let command = tenmoku(&caller, &["--wait", "a.rs", "b.rs"]);
    until_tabs(&one, &[s.at("one/a.rs"), s.at("one/b.rs")], &mut cx_one);

    close_active(&one, &mut cx_one);
    assert_eq!(tabs(&one, &mut cx_one), [s.at("one/a.rs")]);
    assert_eq!(unanswered(&link, &cx_one), 1, "a tab is still open");
    close_active(&one, &mut cx_one);
    assert_eq!(finished(command, &mut cx_one), Ok(()));
}

#[gpui::test]
fn a_tab_in_another_window_on_the_host_keeps_the_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let (two, mut cx_two) = s.window("two", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller_two = s.caller(&two, "one", &mut cx_two);
    assert_eq!(
        finished(tenmoku(&caller_two, &["a.rs"]), &mut cx_two),
        Ok(())
    );
    let caller = s.caller(&one, "one", &mut cx_one);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until_tabs(&one, &[s.at("one/a.rs")], &mut cx_one);

    close_active(&one, &mut cx_one);
    assert_eq!(
        unanswered(&link, &cx_one),
        1,
        "the other window has a tab of it"
    );
    close_active(&two, &mut cx_two);
    assert_eq!(finished(command, &mut cx_two), Ok(()));
}

#[gpui::test]
fn closing_the_window_returns_the_wait_though_the_session_ends(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    // Another host's window: a context to wait with.
    let (other, mut cx_other) = window_on(
        &ProjectLocation::parse(&format!("ssh://argon{}", s.at("two").display())).unwrap(),
        cx,
    );
    let caller = s.caller(&one, "one", &mut cx_one);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until_tabs(&one, &[s.at("one/a.rs")], &mut cx_one);

    drop(one);
    cx_one.update(|window, _| window.remove_window());
    assert_eq!(finished(command, &mut cx_other), Ok(()));
    drop(other);
}

#[gpui::test]
fn an_interrupted_wait_leaves_the_tabs_and_the_next_command_works(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    let socket = ask(&caller, &s.at("one/a.rs"));
    until_tabs(&one, &[s.at("one/a.rs")], &mut cx_one);
    assert_eq!(unanswered(&link, &cx_one), 1);

    drop(socket);
    until(&mut cx_one, "the wait to be forgotten", |cx| {
        unanswered(&link, cx) == 0
    });
    assert_eq!(tabs(&one, &mut cx_one), [s.at("one/a.rs")]);
    assert_eq!(finished(tenmoku(&caller, &["b.rs"]), &mut cx_one), Ok(()));
}

#[gpui::test]
fn a_file_that_fails_to_open_holds_no_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    let locked = s.at("one/locked.rs");
    fs::write(&locked, "").unwrap();
    let mode = |mode| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(&locked, mode).unwrap();
    };
    mode(0o000);
    let command = tenmoku(&caller, &["--wait", "locked.rs"]);
    assert_eq!(finished(command, &mut cx_one), Ok(()));
    mode(0o600);
    assert_eq!(tabs(&one, &mut cx_one), [] as [PathBuf; 0]);
}

#[gpui::test]
fn an_interrupted_command_is_forgotten_while_its_file_is_still_opening(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    // An open waits for a Save As to its file.
    let path = s.at("one/a.rs");
    let saving = crate::open::reserve(
        fe_buffer::Buffer::new("").id(),
        path.clone(),
        crate::open::file_identity(&path),
    );
    let socket = ask(&caller, &s.at("one/a.rs"));
    until(&mut cx_one, "the request", |cx| unanswered(&link, cx) == 1);
    assert_eq!(tabs(&one, &mut cx_one), [] as [PathBuf; 0]);

    drop(socket);
    until(&mut cx_one, "the request to be forgotten", |cx| {
        unanswered(&link, cx) == 0
    });
    assert_eq!(tabs(&one, &mut cx_one), [] as [PathBuf; 0], "still opening");
    drop(saving);
    until_tabs(&one, &[path], &mut cx_one);
}

#[gpui::test]
fn a_tab_at_another_path_to_the_file_keeps_the_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    std::os::unix::fs::symlink(s.at("one/a.rs"), s.at("two/link.rs")).unwrap();
    let (one, mut cx_one) = s.window("one", cx);
    let (two, mut cx_two) = s.window("two", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller_two = s.caller(&two, "two", &mut cx_two);
    let opened = tenmoku(&caller_two, &["link.rs", "b.rs"]);
    assert_eq!(finished(opened, &mut cx_two), Ok(()));
    let caller = s.caller(&one, "one", &mut cx_one);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until_tabs(&one, &[s.at("one/a.rs")], &mut cx_one);

    close_active(&one, &mut cx_one);
    until_told(&mut cx_one);
    assert_eq!(unanswered(&link, &cx_one), 1, "link.rs is a.rs");
    // Another file's tab isn't.
    close_active(&two, &mut cx_two);
    assert_eq!(tabs(&two, &mut cx_two), [s.at("two/link.rs")]);
    until_told(&mut cx_two);
    assert_eq!(unanswered(&link, &cx_one), 1, "link.rs is still open");
    close_active(&two, &mut cx_two);
    assert_eq!(finished(command, &mut cx_two), Ok(()));
}

#[gpui::test]
fn another_files_tab_doesnt_keep_the_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    assert_eq!(finished(tenmoku(&caller, &["b.rs"]), &mut cx_one), Ok(()));
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until_tabs(&one, &[s.at("one/b.rs"), s.at("one/a.rs")], &mut cx_one);

    close_active(&one, &mut cx_one);
    assert_eq!(finished(command, &mut cx_one), Ok(()));
    assert_eq!(tabs(&one, &mut cx_one), [s.at("one/b.rs")]);
}

#[gpui::test]
fn an_alias_of_a_file_deleted_since_keeps_the_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    std::os::unix::fs::symlink("../one/a.rs", s.at("two/link.rs")).unwrap();
    alias_keeps_the_wait(&s, cx, || fs::remove_file(s.at("one/a.rs")).unwrap());
}

#[gpui::test]
fn an_alias_of_a_new_file_keeps_the_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    fs::remove_file(s.at("one/a.rs")).unwrap();
    std::os::unix::fs::symlink("../one/a.rs", s.at("two/link.rs")).unwrap();
    alias_keeps_the_wait(&s, cx, || {});
}

/// Waits on one/a.rs with two/link.rs, a symlink to it, open too, and closes
/// its tab after `between`: the wait lasts until the symlink's closes.
fn alias_keeps_the_wait(s: &Session, cx: &mut TestAppContext, between: impl FnOnce()) {
    let (one, mut cx_one) = s.window("one", cx);
    let (two, mut cx_two) = s.window("two", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller_two = s.caller(&two, "two", &mut cx_two);
    assert_eq!(
        finished(tenmoku(&caller_two, &["link.rs"]), &mut cx_two),
        Ok(())
    );
    assert_eq!(tabs(&two, &mut cx_two), [s.at("two/link.rs")]);
    let caller = s.caller(&one, "one", &mut cx_one);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until_tabs(&one, &[s.at("one/a.rs")], &mut cx_one);

    between();
    close_active(&one, &mut cx_one);
    until_told(&mut cx_one);
    assert_eq!(unanswered(&link, &cx_one), 1, "link.rs is a.rs");
    close_active(&two, &mut cx_two);
    assert_eq!(finished(command, &mut cx_two), Ok(()));
}

/// Waits for the host to have said which files the tabs are, for each wait
/// that has asked.
fn until_told(cx: &mut VisualTestContext) {
    until(cx, "the host to say which files are open", |cx| {
        cx.update(|_, cx| crate::remote_window::opens_told(cx))
    });
}

/// The host's files, where resolving a file named `a.rs` waits while held.
#[derive(Clone)]
struct Gate {
    local: Arc<LocalTreeFs>,
    /// Whether it's held, and whether a call waits.
    state: Arc<(Mutex<(bool, bool)>, Condvar)>,
}

impl Gate {
    fn new() -> Gate {
        Gate {
            local: Arc::new(LocalTreeFs::new()),
            state: Arc::default(),
        }
    }

    fn hold(&self, held: bool) {
        self.state.0.lock().unwrap().0 = held;
        self.state.1.notify_all();
    }

    fn reached(&self) -> bool {
        self.state.0.lock().unwrap().1
    }
}

impl FsHost for Gate {
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        self.local.read(path)
    }

    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError> {
        self.local.write_atomic(path, bytes, expect)
    }

    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        self.local.stat(path)
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.local.list_dir(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        if path.ends_with("a.rs") {
            let (state, changed) = &*self.state;
            let mut state = state.lock().unwrap();
            while state.0 {
                state.1 = true;
                state = changed.wait(state).unwrap();
            }
        }
        self.local.canonicalize(path)
    }
}

#[gpui::test]
fn closing_the_last_window_returns_the_wait_though_the_host_is_resolving(cx: &mut TestAppContext) {
    let gate = Gate::new();
    let s = Session::with_fs(Arc::new(gate.clone()), cx);
    let (one, mut cx_one) = s.window("one", cx);
    // Another host's window: a context to wait with.
    let argon = ProjectLocation::parse(&format!("ssh://argon{}", s.at("two").display())).unwrap();
    let (_other, mut cx_other) = window_on(&argon, cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    gate.hold(true);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until(&mut cx_one, "the host to be asked", |_| gate.reached());

    drop(one);
    cx_one.update(|window, _| window.remove_window());
    assert_eq!(finished(command, &mut cx_other), Ok(()));
    gate.hold(false);
}

#[gpui::test]
fn closing_the_tabs_returns_the_wait_though_the_host_is_resolving(cx: &mut TestAppContext) {
    let gate = Gate::new();
    let s = Session::with_fs(Arc::new(gate.clone()), cx);
    let (one, mut cx_one) = s.window("one", cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    gate.hold(true);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until(&mut cx_one, "the host to be asked", |_| gate.reached());

    close_active(&one, &mut cx_one);
    assert_eq!(finished(command, &mut cx_one), Ok(()));
    gate.hold(false);
}

#[gpui::test]
fn closing_the_last_window_returns_a_wait_still_opening_its_file(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let argon = ProjectLocation::parse(&format!("ssh://argon{}", s.at("two").display())).unwrap();
    let (_other, mut cx_other) = window_on(&argon, cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    let path = s.at("one/a.rs");
    let _saving = crate::open::reserve(
        fe_buffer::Buffer::new("").id(),
        path.clone(),
        crate::open::file_identity(&path),
    );
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until(&mut cx_one, "the request", |cx| unanswered(&link, cx) == 1);

    drop((one, link));
    cx_one.update(|window, _| window.remove_window());
    assert_eq!(finished(command, &mut cx_other), Ok(()));
}

#[gpui::test]
fn disconnecting_ends_a_wait(cx: &mut TestAppContext) {
    let s = Session::new(cx);
    let (one, mut cx_one) = s.window("one", cx);
    let link = connect(&neon(&s.at("one")), cx);
    let caller = s.caller(&one, "one", &mut cx_one);
    let command = tenmoku(&caller, &["--wait", "a.rs"]);
    until_tabs(&one, &[s.at("one/a.rs")], &mut cx_one);

    choose(&one, PillAction::Disconnect, &mut cx_one);
    assert!(
        finished(command, &mut cx_one).is_err(),
        "its file isn't closed"
    );
    until(&mut cx_one, "the wait to be forgotten", |cx| {
        unanswered(&link, cx) == 0
    });
    assert_eq!(tabs(&one, &mut cx_one), [s.at("one/a.rs")]);
}
