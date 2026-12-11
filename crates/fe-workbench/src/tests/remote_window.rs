//! Remote windows over a tenmoku-server session served in this process
//! (D § 6, § 11; design § 1, § 4). The server serves a folder at
//! [`HOST_ROOT`], a path that isn't on this machine: it maps it to a
//! temporary folder ([`Mapped`]), so what a window shows of it came through
//! the session, never through this machine's files at the same path.
//!
//! Tests connect before a window opens ([`connect_remote`]): GPUI's test
//! scheduler runs background work on the test thread, where a window's
//! read waiting for the connect would stall it.

#![cfg(unix)]

use std::{
    cell::RefCell,
    fs, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
};

use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme};
use fe_host::{DirEntry, DiskStamp, FsHost, ListReply, ListRequest, Stat, WriteError, WriteExpect};
use fe_remote_client::{ConnectError, Connection, Failed};
use fe_remote_proto::{
    BUILD, Config as MuxConfig, Location, Mux, PathBytes, SessionToken, window::INITIAL_WINDOW,
};
use gpui::{App, AppContext as _, Entity, TestAppContext, VisualTestContext, WindowHandle};

use super::{panel, rows};
use crate::{
    Dial, Launch, PillAction, Workbench,
    remote_window::{RemoteLink, connect_remote, link_of, pill_entity},
};

/// A dropped link reconnecting (D § 7): over [`Served::dial_daemon`].
#[path = "remote_reconnect.rs"]
mod remote_reconnect;

/// The served folder, as the host has it: not on this machine.
pub(super) const HOST_ROOT: &str = "/tenmoku-remote-test/app";

/// `rel` under [`HOST_ROOT`].
pub(super) fn on_host(rel: &str) -> PathBuf {
    Path::new(HOST_ROOT).join(rel)
}

/// `ssh://neon` and `path` on it.
pub(super) fn neon(path: &Path) -> ProjectLocation {
    ProjectLocation::parse(&format!("ssh://neon{}", path.display())).unwrap()
}

/// The server's files: this machine's under `real`, as [`HOST_ROOT`]; each
/// call recorded with the path it was asked for.
struct Mapped {
    real: PathBuf,
    local: fe_project::LocalTreeFs,
    calls: Arc<Mutex<Vec<(&'static str, PathBuf)>>>,
}

impl Mapped {
    fn map(&self, call: &'static str, path: &Path) -> PathBuf {
        self.calls.lock().unwrap().push((call, path.to_owned()));
        match path.strip_prefix(HOST_ROOT) {
            Ok(rest) => self.real.join(rest),
            Err(_) => path.to_owned(),
        }
    }
}

impl FsHost for Mapped {
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        self.local.read(&self.map("read", path))
    }

    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError> {
        (self.local).write_atomic(&self.map("write", path), bytes, expect)
    }

    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        self.local.stat(&self.map("stat", path))
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.local.list_dir(&self.map("list_dir", path))
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        let real = self.local.canonicalize(&self.map("canonicalize", path))?;
        Ok(match real.strip_prefix(&self.real) {
            Ok(rest) if rest.as_os_str().is_empty() => PathBuf::from(HOST_ROOT),
            Ok(rest) => Path::new(HOST_ROOT).join(rest),
            Err(_) => real,
        })
    }

    fn list_tree(&self, request: &ListRequest) -> ListReply {
        let root = self.map("list_tree", &request.root.join(&request.rel));
        let root = root
            .ancestors()
            .nth(request.rel.components().count())
            .unwrap();
        self.local.list_tree(&ListRequest {
            root: root.to_owned(),
            ..request.clone()
        })
    }
}

/// A session of [`Mapped`] files, served in this process, and what it has
/// been asked.
pub(super) struct Served {
    /// The folder the host serves as [`HOST_ROOT`].
    pub(super) real: tempfile::TempDir,
    calls: Arc<Mutex<Vec<(&'static str, PathBuf)>>>,
    /// The connects asked of the dialer, each with its dev server.
    pub(super) dials: Arc<Mutex<Vec<Option<PathBuf>>>>,
    /// Each connect's sign-in helper, if it was given a window's prompts.
    pub(super) sign_ins: Arc<Mutex<Vec<Option<Vec<std::ffi::OsString>>>>>,
}

impl Served {
    /// A folder holding `files` (relative path, text), served as
    /// [`HOST_ROOT`], every connect dialing a new session of it.
    pub(super) fn new(files: &[(&str, &str)]) -> Served {
        let real = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let path = real.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        assert!(
            !Path::new(HOST_ROOT).exists(),
            "{HOST_ROOT} must not be on this machine"
        );
        Served {
            real,
            calls: Arc::default(),
            dials: Arc::default(),
            sign_ins: Arc::default(),
        }
    }

    /// Has remote windows connect to a session of these files.
    pub(super) fn dial(&self, cx: &mut App) {
        let fs = self.mapped();
        let (dials, sign_ins) = (self.dials.clone(), self.sign_ins.clone());
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                dials.lock().unwrap().push(dial.dev_server.clone());
                (sign_ins.lock().unwrap()).push(dial.sign_in.map(|sign_in| sign_in.helper));
                Ok(session(Arc::new(fs())))
            }),
        );
    }

    /// Has remote windows connect to a daemon serving these files, which
    /// keeps a session whose link drops for its grace, so a reconnect can
    /// resume it (D § 7).
    pub(super) fn dial_daemon(&self, cx: &mut App) -> Daemon {
        // Short, for the socket's path.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let paths = tenmoku_server::Paths::new(BUILD, Some(dir.path()), Some(dir.path())).unwrap();
        let clock = tenmoku_server::clock::ManualClock::new();
        let fs = self.mapped();
        let config = tenmoku_server::Config {
            clock: tenmoku_server::clock::Clock::Manual(clock.clone()),
            grace: tenmoku_server::GRACE,
            hosts: Arc::new(move || tenmoku_server::Hosts {
                fs: Arc::new(fs()),
                ..tenmoku_server::Hosts::local()
            }),
            ..Default::default()
        };
        let daemon = tenmoku_server::Daemon::claim(paths, config)
            .unwrap()
            .expect("no other daemon in the test's folder");
        let served = Daemon {
            clock,
            links: Arc::default(),
            down: Arc::default(),
            resumes: Arc::default(),
            steps: Arc::default(),
            _dir: dir,
        };
        let (links, down, resumes, steps) = (
            served.links.clone(),
            served.down.clone(),
            served.resumes.clone(),
            served.steps.clone(),
        );
        let (dials, sign_ins) = (self.dials.clone(), self.sign_ins.clone());
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                dials.lock().unwrap().push(dial.dev_server.clone());
                (sign_ins.lock().unwrap()).push(dial.sign_in.map(|sign_in| sign_in.helper));
                resumes
                    .lock()
                    .unwrap()
                    .push(dial.resume.as_ref().map(|r| r.session));
                if down.load(Ordering::SeqCst) {
                    return Err(Failed {
                        error: ConnectError::Ssh {
                            host: "neon".into(),
                            line: "ssh: connect to host neon port 22: Connection refused".into(),
                        },
                        log: String::new(),
                    });
                }
                for step in std::mem::take(&mut *steps.lock().unwrap()) {
                    (dial.on_state)(step);
                }
                let (client, server) = UnixStream::pair().unwrap();
                links.lock().unwrap().push(client.try_clone().unwrap());
                let daemon = daemon.clone();
                thread::spawn(move || {
                    let _ = daemon.serve(tenmoku_server::socket_link(server).unwrap());
                });
                let link = tenmoku_server::socket_link(client).unwrap();
                let (mux, welcome) =
                    Mux::client(link, client_mux(), location(), dial.resume).unwrap();
                Ok(Connection::over(mux, welcome))
            }),
        );
        served
    }

    /// Makes the server's files: this machine's under the served folder,
    /// as [`HOST_ROOT`], each call recorded.
    fn mapped(&self) -> impl Fn() -> Mapped + Send + Sync + 'static {
        let real = dunce::canonicalize(self.real.path()).unwrap();
        let calls = self.calls.clone();
        move || Mapped {
            real: real.clone(),
            local: fe_project::LocalTreeFs::new(),
            calls: calls.clone(),
        }
    }

    /// Whether the host was asked `call` at `path`.
    pub(super) fn asked(&self, call: &str, path: &Path) -> bool {
        (self.calls.lock().unwrap().iter()).any(|(c, p)| *c == call && p == path)
    }

    /// A file of the served folder, as this machine has it.
    pub(super) fn real(&self, rel: &str) -> PathBuf {
        self.real.path().join(rel)
    }
}

/// [`Served::dial_daemon`]'s daemon: its clock, its links, and what each
/// dial asked.
pub(super) struct Daemon {
    /// What the daemon's grace reads.
    pub(super) clock: tenmoku_server::clock::ManualClock,
    /// Each link's client end, to cut.
    links: Arc<Mutex<Vec<UnixStream>>>,
    /// The host doesn't answer: a dial fails as ssh's does.
    pub(super) down: Arc<std::sync::atomic::AtomicBool>,
    /// The session each dial asked to resume.
    pub(super) resumes: Arc<Mutex<Vec<Option<SessionToken>>>>,
    /// The steps the next dial reports before it connects, as an install
    /// on the way does.
    pub(super) steps: Arc<Mutex<Vec<crate::PillState>>>,
    _dir: tempfile::TempDir,
}

impl Daemon {
    /// Cuts the newest link, as a network that drops does: both ends see
    /// it end.
    pub(super) fn cut(&self) {
        let link = self.links.lock().unwrap().pop().expect("a link");
        link.shutdown(std::net::Shutdown::Both).ok();
    }

    /// Makes the host answer, or not.
    pub(super) fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }
}

/// The handshake's mux settings: no heartbeat, which would run on real
/// time.
fn client_mux() -> MuxConfig {
    MuxConfig {
        heartbeat: None,
        window: INITIAL_WINDOW,
        ..MuxConfig::default()
    }
}

/// The location the handshake names.
fn location() -> Location {
    Location {
        destination: "neon".into(),
        path: PathBytes(HOST_ROOT.as_bytes().to_vec()),
    }
}

/// A connection to a tenmoku-server session serving `fs`, in this process.
fn session(fs: Arc<dyn FsHost>) -> Connection {
    let local = tenmoku_server::Hosts::local();
    let hosts = tenmoku_server::Hosts { fs, ..local };
    let (client, server) = UnixStream::pair().unwrap();
    let config = tenmoku_server::Config {
        hosts: Arc::new(move || hosts.clone()),
        ..Default::default()
    };
    let server = tenmoku_server::socket_link(server).unwrap();
    thread::spawn(move || tenmoku_server::serve(server, config));
    let link = tenmoku_server::socket_link(client).unwrap();
    let (mux, welcome) = Mux::client(link, client_mux(), location(), None).unwrap();
    Connection::over(mux, welcome)
}

/// The app, with remote windows opening through [`open_window`], recorded.
pub(super) fn app(cx: &mut TestAppContext) -> Rc<RefCell<Vec<ProjectLocation>>> {
    cx.executor().allow_parking();
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let opened = Rc::new(RefCell::new(Vec::new()));
    let recorded = opened.clone();
    cx.update(|cx| {
        crate::set_remote_window_opener(cx, move |location, cx| {
            recorded.borrow_mut().push(location.clone());
            Some(open_window(location, cx))
        })
    });
    opened
}

/// A window on the remote `location`, as the app builds one: its host's
/// hosts, joined to its link, with the title bar drawn.
pub(super) fn open_window(location: ProjectLocation, cx: &mut App) -> WindowHandle<Workbench> {
    let ProjectLocation::Remote { path, .. } = &location else {
        panic!("{location} isn't remote");
    };
    let launch = Launch {
        root: Some(crate::root_path(path)),
        file: None,
    };
    let hosts = crate::remote_hosts(&location, cx);
    let window = cx
        .open_window(gpui::WindowOptions::default(), |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            let settings = EditorSettings::default();
            let workbench = cx.new(|cx| {
                let mut workbench = Workbench::with_location(
                    launch,
                    Some(location),
                    hosts,
                    theme,
                    settings,
                    window,
                    cx,
                );
                workbench.set_title_bar(true, cx);
                workbench
            });
            crate::attach_remote(&workbench, window, cx);
            workbench
        })
        .unwrap();
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    window
}

/// Connects to the host of `location`, and lets the connect land.
pub(super) fn connect(location: &ProjectLocation, cx: &mut TestAppContext) -> Entity<RemoteLink> {
    let link = cx.update(|cx| connect_remote(location, cx));
    cx.run_until_parked();
    link
}

/// A remote window on `location`, connected first, in a visual context.
pub(super) fn window_on(
    location: &ProjectLocation,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, VisualTestContext) {
    connect(location, cx);
    let window = cx.update(|cx| open_window(location.clone(), cx));
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    draw(&mut vcx);
    (workbench, vcx)
}

/// Lets background work land, then draws a frame.
pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// The window's tabs' paths.
fn tab_paths(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<PathBuf> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    pane.read_with(cx, |pane, cx| {
        (pane.tabs().iter())
            .filter_map(|tab| tab.editor()?.read(cx).model().path().map(Path::to_owned))
            .collect()
    })
}

/// Runs the pill's menu item `action`, as a click on it does.
pub(super) fn choose(
    workbench: &Entity<Workbench>,
    action: PillAction,
    cx: &mut VisualTestContext,
) {
    let id = workbench.entity_id();
    let pill = cx
        .update(|_, cx| pill_entity(id, cx))
        .expect("a remote window");
    cx.update(|window, cx| pill.update(cx, |pill, cx| pill.toggle_menu(window, cx)));
    draw(cx);
    let ix = pill.read_with(cx, |pill, _| {
        let items = pill.menu_items().expect("the menu is open");
        items.iter().position(|item| *item == action)
    });
    let ix = ix.unwrap_or_else(|| panic!("{action:?} isn't in the menu"));
    cx.update(|window, cx| pill.update(cx, |pill, cx| pill.choose(ix, window, cx)));
    draw(cx);
}

#[gpui::test]
fn the_tree_lists_the_hosts_folder(cx: &mut TestAppContext) {
    let served = Served::new(&[
        ("README.md", "# app\n"),
        ("src/main.rs", "fn main() {}\n"),
        ("src/util/mod.rs", "\n"),
    ]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    let panel = panel(&workbench, cx);
    assert_eq!(
        rows(&panel, cx),
        [(0, "src".to_owned()), (0, "README.md".to_owned())]
    );
    assert!(served.asked("list_tree", Path::new(HOST_ROOT)), "the root");

    // Expanding a folder lists it there too.
    panel.update(cx, |panel, cx| panel.reveal(on_host("src/main.rs"), cx));
    draw(cx);
    assert_eq!(
        rows(&panel, cx),
        [
            (0, "src".to_owned()),
            (1, "util".to_owned()),
            (1, "main.rs".to_owned()),
            (0, "README.md".to_owned()),
        ]
    );
    assert!(served.asked("list_tree", &on_host("src")), "src");
}

#[gpui::test]
fn a_host_side_change_reloads_a_clean_buffer(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "mine\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    // Opened from the host: a tab's own open through the window's FsHost
    // is T2260's.
    let path = on_host("a.txt");
    let hosts = workbench.read_with(cx, |workbench, _| workbench.hosts.clone());
    let buffer = crate::loader::read_on(&*hosts.fs, path.clone())
        .unwrap()
        .unwrap();
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    pane.update(cx, |pane, cx| {
        pane.add(fe_editor::EditorModel::new(buffer, Some(path.clone())), cx)
    });
    draw(cx);
    assert_eq!(tab_paths(&workbench, cx), std::slice::from_ref(&path));

    // Changed on the host, a different length so the stamp differs.
    fs::write(served.real("a.txt"), "theirs, longer\n").unwrap();
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.check_open_files(window, cx)
    });
    draw(cx);

    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let text = editor.read_with(cx, |editor, _| editor.model().text().to_string());
    assert_eq!(text, "theirs, longer\n");
    assert!(served.asked("read", &path), "read again from the host");
}

#[gpui::test]
fn windows_on_one_host_share_its_connection(cx: &mut TestAppContext) {
    let served = Served::new(&[("a/x.txt", "\n"), ("b/y.txt", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (a, mut acx) = window_on(&neon(&on_host("a")), cx);
    let (b, mut bcx) = window_on(&neon(&on_host("b")), cx);
    assert_eq!(served.dials.lock().unwrap().len(), 1, "one connect");
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|cx| link_of(&host, cx)).expect("the host's link");
    for (workbench, cx) in [(&a, &mut acx), (&b, &mut bcx)] {
        let id = workbench.entity_id();
        let pill = cx.update(|_, cx| pill_entity(id, cx)).unwrap();
        let same = pill.read_with(cx, |pill, _| pill.link() == &link);
        assert!(same, "each window's pill shows the one link");
    }
    let names = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| {
        let panel = panel(workbench, cx);
        rows(&panel, cx)
    };
    assert_eq!(names(&a, &mut acx), [(0, "x.txt".to_owned())]);
    assert_eq!(names(&b, &mut bcx), [(0, "y.txt".to_owned())]);
}

#[gpui::test]
fn a_file_uri_opens_in_the_window_on_its_folder(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "fn main() {}\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    opened.borrow_mut().clear();
    let file = on_host("src/main.rs");
    cx.update(|_, cx| crate::open_remote(neon(&file), cx));
    draw(cx);
    assert!(opened.borrow().is_empty(), "no new window");
    assert_eq!(tab_paths(&workbench, cx), [file]);
}

#[gpui::test]
fn a_file_uri_with_no_folder_window_opens_one_on_its_directory(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "fn main() {}\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    connect(&neon(Path::new(HOST_ROOT)), cx);
    let file = on_host("src/main.rs");
    cx.update(|cx| crate::open_remote(neon(&file), cx));
    cx.run_until_parked();
    assert_eq!(*opened.borrow(), [neon(&on_host("src"))]);
    let window = (cx.windows().into_iter())
        .find_map(|window| window.downcast::<Workbench>())
        .expect("the folder's window");
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    draw(&mut vcx);
    assert_eq!(tab_paths(&workbench, &mut vcx), [file]);
}

#[gpui::test]
fn the_connect_reads_remote_dev_server_from_user_settings(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    fs::write(&user, "[remote]\ndev_server = \"/opt/tenmoku-server\"\n").unwrap();
    let store = fe_config::SettingsStore::load(Some(user), None).into_inner();
    let (_sender, batches) = kiln_platform::config::batch_channel();
    let _service = cx.update(|cx| {
        kiln_platform::config::ConfigService::new()
            .settings(store)
            .start_with(batches, cx)
    });
    cx.update(|cx| served.dial(cx));
    window_on(&neon(Path::new(HOST_ROOT)), cx);
    assert_eq!(
        *served.dials.lock().unwrap(),
        [Some(PathBuf::from("/opt/tenmoku-server"))]
    );
}

#[gpui::test]
fn show_log_shows_the_connection_log(cx: &mut TestAppContext) {
    app(cx);
    const LOG: &str = "ssh: connect to host neon port 22: Connection refused";
    cx.update(|cx| {
        crate::set_dialer(
            cx,
            Arc::new(|_| {
                Err(Failed {
                    error: ConnectError::Spawn {
                        what: "ssh neon".into(),
                        error: io::ErrorKind::ConnectionRefused.into(),
                    },
                    log: LOG.into(),
                })
            }),
        )
    });
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    choose(&workbench, PillAction::ShowLog, cx);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    let (text, read_only) = editor.read_with(cx, |editor, _| {
        (editor.model().text().to_string(), editor.is_read_only())
    });
    assert!(text.starts_with(LOG), "{text}");
    assert!(read_only, "a log isn't edited");
}

/// A new untitled tab in `workbench`'s pane, with `text` typed into it.
fn type_in_new_tab(workbench: &Entity<Workbench>, text: &str, cx: &mut VisualTestContext) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let model = fe_editor::EditorModel::new(fe_buffer::Buffer::from_file_contents(""), None);
    pane.update(cx, |pane, cx| pane.add(model, cx));
    draw(cx);
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(&editor, cx), cx));
    cx.simulate_input(text);
    draw(cx);
}

#[gpui::test]
fn close_remote_window_asks_about_unsaved_edits_first(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    type_in_new_tab(&workbench, "unsaved", cx);
    choose(&workbench, PillAction::CloseWindow, cx);
    assert!(cx.pending_prompt().is_some(), "asked about the unsaved tab");
    let open = cx.update(|window, cx| cx.windows().contains(&window.window_handle()));
    assert!(open, "not closed while it asks");
}

#[gpui::test]
fn a_window_opened_on_a_file_stays_if_a_tab_was_opened_in_it_meanwhile(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "fn main() {}\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    let link = connect(&neon(Path::new(HOST_ROOT)), cx);
    // Down: whether a location is a file is known only once it's back, so
    // a window opens on it meanwhile.
    link.update(cx, |link, cx| link.disconnect(cx));
    let file = on_host("src/main.rs");
    cx.update(|cx| crate::open_remote(neon(&file), cx));
    assert_eq!(*opened.borrow(), [neon(&file)]);
    let window = (cx.windows().into_iter())
        .find_map(|window| window.downcast::<Workbench>())
        .expect("the window on the file's location");
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    type_in_new_tab(&workbench, "kept", &mut vcx);
    choose(&workbench, PillAction::Reconnect, &mut vcx);
    cx.run_until_parked();
    // It stays, a window on the file's folder now, with the file open.
    assert_eq!(*opened.borrow(), [neon(&file)], "no second window");
    assert_eq!(cx.windows().len(), 1);
    let folder = neon(&on_host("src"));
    let location = workbench.read_with(cx, |workbench, _| workbench.location().cloned());
    assert_eq!(location, Some(folder));
    let root = panel(&workbench, &mut vcx).read_with(&vcx, |panel, _| {
        panel.tree().map(|tree| tree.root_path().to_path_buf())
    });
    assert_eq!(root, Some(on_host("src")), "a tree on the folder");
    assert!(tab_paths(&workbench, &mut vcx).contains(&file));
    // Opening the file again comes back to it, the file's tab active.
    cx.update(|cx| crate::open_remote(neon(&file), cx));
    cx.run_until_parked();
    assert_eq!(*opened.borrow(), [neon(&file)]);
    assert_eq!(super::active_path(&workbench, &mut vcx), Some(file));
}

#[gpui::test]
fn two_opens_of_one_folder_while_connected_open_one_window(cx: &mut TestAppContext) {
    let served = Served::new(&[("src/main.rs", "fn main() {}\n")]);
    let opened = app(cx);
    cx.update(|cx| served.dial(cx));
    connect(&neon(Path::new(HOST_ROOT)), cx);
    let folder = neon(&on_host("src"));
    // Both ask the host what it is before either hears back.
    cx.update(|cx| {
        crate::open_remote(folder.clone(), cx);
        crate::open_remote(folder.clone(), cx);
    });
    cx.run_until_parked();
    assert_eq!(*opened.borrow(), [folder]);
}

#[gpui::test]
fn opening_a_remote_folder_keeps_the_local_recent_at_its_path(cx: &mut TestAppContext) {
    use fe_config::recent::{self, Entry, RecentList};
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("recent.toml");
    // A local folder at the same path as the host's.
    recent::record(&file, Entry::Folder(Path::new(HOST_ROOT))).unwrap();
    cx.update(|cx| crate::workbench::recent_picker::set_recent_file(cx, file.clone()));
    cx.update(|cx| served.dial(cx));
    window_on(&neon(Path::new(HOST_ROOT)), cx);
    cx.run_until_parked();
    let (list, _) = RecentList::load(&file);
    let local = ProjectLocation::Local(PathBuf::from(HOST_ROOT));
    assert_eq!(list.folders, [neon(Path::new(HOST_ROOT)), local]);
}

#[gpui::test]
fn a_remote_window_is_titled_with_its_folder_and_host(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    let (title, project) = workbench.read_with(cx, |workbench, cx| {
        let title = workbench.shell().read(cx).title().clone();
        (title, workbench.title_bar_name())
    });
    assert_eq!(kiln_l10n::strip_isolates(&title), "app — neon");
    assert_eq!(kiln_l10n::strip_isolates(&project), "app — neon");
    let drawn = crate::title_bar::DRAWN.with_borrow(|drawn| {
        (drawn.iter())
            .find(|(id, _)| *id == "title-project")
            .map(|(_, name)| kiln_l10n::strip_isolates(name).into_owned())
    });
    assert_eq!(drawn.as_deref(), Some("Project: app — neon"), "project ▾");
}

#[gpui::test]
fn a_connect_from_a_window_asks_for_sign_in_there(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    let dir = tempfile::tempdir().unwrap();
    let helper = vec!["tenmoku".into(), "--askpass".into()];
    cx.update(|cx| crate::git_askpass::set_git_askpass(cx, helper.clone(), dir.path().into()));
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    link.update(cx, |link, cx| link.disconnect(cx));
    choose(&workbench, PillAction::Reconnect, cx);
    draw(cx);
    // The first connect was the test's, from no window.
    assert_eq!(*served.sign_ins.lock().unwrap(), [None, Some(helper)]);
}

#[test]
fn a_sign_in_prompt_reads_as_needs_sign_in_until_answered() {
    use fe_git::{AskpassRequest, askpass::Withdrawn};
    let states = Arc::new(Mutex::new(Vec::new()));
    let told = states.clone();
    let on_state: Arc<dyn Fn(crate::PillState) + Send + Sync> =
        Arc::new(move |state| told.lock().unwrap().push(state));
    let asked = states.clone();
    let answer: crate::git_askpass::Answer =
        Arc::new(move |request: &AskpassRequest, _: &Withdrawn| {
            // Waiting for the user: the pill says so meanwhile.
            assert_eq!(*asked.lock().unwrap(), [crate::PillState::NeedsSignIn]);
            (request.prompt != "cancel").then(|| "hunter2".to_owned())
        });
    let answer = crate::remote_window::signing_in(answer, on_state);
    let request = |prompt: &str| AskpassRequest {
        remote: "neon".into(),
        prompt: prompt.into(),
    };
    assert_eq!(
        answer(&request("Password:"), &Withdrawn::default()).as_deref(),
        Some("hunter2")
    );
    assert_eq!(
        std::mem::take(&mut *states.lock().unwrap()),
        [crate::PillState::NeedsSignIn, crate::PillState::Connecting]
    );
    // Cancelled: the connect fails, and says so itself.
    assert_eq!(answer(&request("cancel"), &Withdrawn::default()), None);
    assert_eq!(*states.lock().unwrap(), [crate::PillState::NeedsSignIn]);
}

#[gpui::test]
fn the_trees_case_rule_is_the_host_folders_own(cx: &mut TestAppContext) {
    let served = Served::new(&[("Readme.md", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    // What the served folder's own file system does, here: its parent on
    // the host (`/tenmoku-remote-test`) isn't served at all.
    let (one, other) = (served.real("Readme.md"), served.real("README.MD"));
    let ignores_case = fs::metadata(&other).is_ok_and(|other| {
        use std::os::unix::fs::MetadataExt as _;
        let one = fs::metadata(&one).unwrap();
        (one.dev(), one.ino()) == (other.dev(), other.ino())
    });
    let panel = panel(&workbench, cx);
    let found = panel.read_with(cx, |panel, _| panel.tree().map(|tree| tree.ignores_case()));
    assert_eq!(found, Some(ignores_case));
}

#[test]
fn a_root_this_machine_shares_keeps_its_own_case_rule() {
    let options = fe_project::TreeOptions::default();
    let here = fe_project::FileTree::open("/", options).unwrap();
    let local = fe_project::LocalTreeFs::new();
    let on = fe_project::FileTree::open_on("/", options, &local).unwrap();
    assert_eq!(
        on.ignores_case(),
        here.ignores_case(),
        "/ asked as open asks"
    );
}
