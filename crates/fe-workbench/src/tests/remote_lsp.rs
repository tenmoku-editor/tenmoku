//! A remote window's language servers (T533, remote 6b; D § 5, § 9 and
//! design § 5 of the remote development decision): each workbench picks
//! its launcher. A remote window's is a `RemoteLauncher` on its own process
//! host, under the consent gate, so its servers start on the host, in the
//! project folder there and on the host's login `PATH`, and never through
//! the app's launcher; its status tooltip names the host. A local window's
//! is the app's launcher, else fe-lsp's `LocalLauncher`, and its process
//! host starts no server.
//!
//! This machine stands in for the host's files. The window's process host
//! records each start and starts nothing, so a server stops at once, with
//! why.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme};
use fe_host::{Pipe, ProcSpec, ProcessHost, ProcessIo};
use fe_lsp::{LaunchCancel, ServerIo, ServerLauncher, ServerSpec};
use gpui::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{Launch, Workbench, set_server_launcher};

/// The host's bin, where its `which` finds every server.
const HOST_BIN: &str = "/tenmoku-remote-test-host/bin";

/// A window's process host that records each start and starts nothing.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<ProcSpec>>>);

impl Recorder {
    fn spawned(&self) -> Vec<ProcSpec> {
        self.0.lock().unwrap().clone()
    }
}

impl ProcessHost for Recorder {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        self.0.lock().unwrap().push(spec);
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a test host",
        ))
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        Some(Path::new(HOST_BIN).join(program))
    }

    fn login_path(&self) -> Option<OsString> {
        Some(HOST_BIN.into())
    }
}

/// The app's launcher: counts its launches and starts nothing.
#[derive(Default)]
struct AppLauncher(AtomicUsize);

impl ServerLauncher for AppLauncher {
    fn launch(&self, _: &ServerSpec, _: &Path, _: &LaunchCancel) -> io::Result<ServerIo> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "the app's"))
    }
}

struct Opened {
    workbench: Entity<Workbench>,
    cx: VisualTestContext,
    host: Recorder,
    app: Arc<AppLauncher>,
    /// The project's folder, resolved.
    root: PathBuf,
    _dir: tempfile::TempDir,
}

/// A window on a project with `src/main.rs`, at the ssh host `neon` if
/// `remote`, its root trusted, the app's launcher an [`AppLauncher`] and
/// its process host a [`Recorder`].
fn opened(cx: &mut TestAppContext, remote: bool) -> Opened {
    opened_with(cx, remote, |_| {})
}

/// [`opened`], with `setup` run on the app before the window opens.
fn opened_with(
    cx: &mut TestAppContext,
    remote: bool,
    setup: impl FnOnce(&mut TestAppContext),
) -> Opened {
    // Its servers start under trust (D § 9): this remote window's root takes
    // the trust `set_root_trust` gives it.
    super::trust_remote_roots_for_test();
    // Server threads wake the workbench's event loop.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    let host = Recorder::default();
    let app = Arc::new(AppLauncher::default());
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        set_server_launcher(cx, app.clone());
    });
    setup(cx);
    let location =
        remote.then(|| ProjectLocation::parse(&format!("ssh://neon{}", root.display())).unwrap());
    let launch = Launch {
        root: Some(root.clone()),
        file: None,
    };
    let process = host.clone();
    let window = cx.add_window(move |window, cx| {
        let mut hosts = crate::local_hosts();
        hosts.process = Arc::new(process);
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        Workbench::with_location(launch, location, hosts, theme, settings, window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut cx = VisualTestContext::from_window(*window, cx);
    workbench.update(&mut cx, |workbench, cx| workbench.set_root_trust(true, cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    let mut opened = Opened {
        workbench,
        cx,
        host,
        app,
        root,
        _dir: dir,
    };
    opened.draw();
    opened
}

impl Opened {
    /// Lets background work land, then draws a frame, twice.
    fn draw(&mut self) {
        for _ in 0..2 {
            fe_test_support::park_then_draw(&mut self.cx);
        }
    }

    /// Draws until `done` holds, which a server's thread makes so. Panics
    /// after 60 s, naming `what`.
    fn until(&mut self, what: &str, done: impl Fn(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.draw();
            std::thread::yield_now();
        }
    }

    /// Opens `src/main.rs`, which starts its language's server.
    fn open_main(&mut self) {
        self.open("src/main.rs");
    }

    /// Opens `name`, under the root, written with `text` first.
    fn open_new(&mut self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
        self.open(name);
    }

    fn open(&mut self, name: &str) {
        let pane = self.workbench.read_with(&self.cx, |w, _| w.pane().clone());
        let path = self.root.join(name);
        (self.cx).update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
        self.draw();
    }

    /// Whether the host was asked to start `program` from its bin.
    fn started(&self, program: &str) -> bool {
        let program = Path::new(HOST_BIN).join(program);
        (self.host.spawned().iter()).any(|spec| spec.program == program.as_os_str())
    }

    /// The language server status item's tooltip, while it has one.
    fn tooltip(&mut self) -> Option<String> {
        self.item(|item| item.tooltip.as_ref().map(ToString::to_string))
    }

    /// The language server status item's text, while there's one.
    fn status(&mut self) -> Option<String> {
        self.item(|item| Some(item.text.to_string()))
    }

    fn item<T>(&mut self, of: impl Fn(&kiln_shell::StatusItem) -> Option<T>) -> Option<T> {
        let bar = self
            .workbench
            .read_with(&self.cx, |w, _| w.status_bar().clone());
        let items = self.cx.read_entity(&bar, |bar, cx| bar.items(cx));
        (items.iter())
            .find(|item| item.id == crate::lsp::ITEM)
            .and_then(of)
    }
}

#[gpui::test]
fn a_remote_window_launches_through_a_remote_launcher_under_the_gate(cx: &mut TestAppContext) {
    let s = opened(cx, true);
    let (remote, local) = s
        .workbench
        .read_with(&s.cx, |w, _| (w.lsp_remote_launcher(), w.lsp_manager()));
    assert_eq!(remote, Some(true));
    assert_eq!(local, Some(false));
}

#[gpui::test]
fn a_remote_windows_server_starts_on_its_host_in_the_project_folder(cx: &mut TestAppContext) {
    let mut s = opened(cx, true);
    s.open_main();
    s.until("a start on the host", |s| !s.host.spawned().is_empty());

    let spawned = s.host.spawned();
    let server = (spawned.iter())
        .find(|spec| spec.program == Path::new(HOST_BIN).join("rust-analyzer").as_os_str())
        .unwrap_or_else(|| panic!("rust-analyzer wasn't started on the host: {spawned:?}"));
    assert_eq!(server.cwd, s.root);
    let path = (server.env.iter()).find(|(name, _)| name == "PATH");
    assert_eq!(
        path.map(|(_, path)| path.as_os_str()),
        Some(OsStr::new(HOST_BIN))
    );
    assert_eq!(
        (server.stdio.stdin, server.stdio.stdout),
        (Pipe::Piped, Pipe::Piped)
    );
    // Never the app's launcher, which would run it on this machine.
    assert_eq!(s.app.0.load(Ordering::SeqCst), 0);
}

#[gpui::test]
fn a_remote_windows_status_tooltip_names_its_host(cx: &mut TestAppContext) {
    let mut s = opened(cx, true);
    s.open_main();
    s.until("the server's status", |s| s.tooltip().is_some());
    let tooltip = s.tooltip().unwrap();
    assert!(tooltip.starts_with("Running on neon\n"), "{tooltip:?}");
}

#[gpui::test]
fn a_local_window_keeps_the_apps_launcher_not_its_process_host(cx: &mut TestAppContext) {
    let mut s = opened(cx, false);
    let remote = s.workbench.read_with(&s.cx, |w, _| w.lsp_remote_launcher());
    assert_eq!(remote, Some(false));
    s.open_main();
    s.until("a launch by the app's launcher", |s| {
        s.app.0.load(Ordering::SeqCst) > 0
    });
    // Nothing started through the process host talks on stdin, as a
    // server would: what does (cargo metadata, for the test runner) isn't
    // one.
    let spawned = s.host.spawned();
    let servers = (spawned.iter()).filter(|spec| spec.stdio.stdin == Pipe::Piped);
    assert_eq!(servers.count(), 0, "{spawned:?}");
    let tooltip = s.tooltip().unwrap_or_default();
    assert!(!tooltip.contains("neon"), "{tooltip:?}");
}

#[gpui::test]
fn a_local_window_without_the_apps_launcher_uses_fe_lsps_own(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let launch = Launch {
        root: Some(root),
        file: None,
    };
    let (workbench, cx) = super::lsp::window(cx, launch);
    cx.run_until_parked();
    let (local, remote) =
        workbench.read_with(&cx, |w, _| (w.lsp_manager(), w.lsp_remote_launcher()));
    assert_eq!(local, Some(true));
    assert_eq!(remote, Some(false));
}

#[gpui::test]
fn a_remote_windows_add_on_is_looked_for_on_its_host(cx: &mut TestAppContext) {
    // ruff runs beside Python's server only where its command is found:
    // the host has it (its `which` finds every server), whatever this
    // machine has.
    let mut s = opened(cx, true);
    s.open_new("main.py", "print(1)\n");
    s.until("ruff to start on the host", |s| s.started("ruff"));
    assert_eq!(s.app.0.load(Ordering::SeqCst), 0);
}

/// An extension's server for files ending `.remotelsp`.
fn hand_extension_server(s: &mut Opened) {
    let mut spec = ServerSpec::new("ext-remotelsp", "/ext/bin/ext-remotelsp");
    spec.languages = vec!["remotelsp".into()];
    s.cx.update(|_, cx| crate::lsp::hand_extension_servers(cx, vec![spec]));
    s.draw();
}

/// The server the active editor's document went to, if any.
fn active_server(s: &mut Opened) -> Option<fe_lsp::ServerId> {
    let placed = s
        .workbench
        .read_with(&s.cx, |w, cx| w.lsp_active_server(cx));
    placed.flatten()
}

#[gpui::test]
fn a_remote_window_runs_no_extensions_server(cx: &mut TestAppContext) {
    // An extension's server is a package on this machine, granted and
    // checked here: none runs on a host.
    let mut s = opened(cx, true);
    hand_extension_server(&mut s);
    s.open_new("a.remotelsp", "x\n");
    assert_eq!(active_server(&mut s), None);
    assert!(!s.started("ext-remotelsp"));
}

#[gpui::test]
fn a_local_window_runs_an_extensions_server(cx: &mut TestAppContext) {
    let mut s = opened(cx, false);
    hand_extension_server(&mut s);
    s.open_new("a.remotelsp", "x\n");
    assert!(active_server(&mut s).is_some());
}

#[gpui::test]
fn a_dangling_symlink_on_the_host_resolves_to_nothing(cx: &mut TestAppContext) {
    use super::remote_window::{Served, app, neon, on_host, window_on};

    // A window connected to a session of the served folder in this process:
    // its hosts are the workbench's, over RemoteHost.
    let served = Served::new(&[("there.rs", "")]);
    std::os::unix::fs::symlink(served.real("gone.rs"), served.real("inside.rs")).unwrap();
    std::os::unix::fs::symlink("/tenmoku-remote-nowhere/x.rs", served.real("outside.rs")).unwrap();
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, cx) = window_on(&neon(&on_host("")), cx);
    let fs = workbench.read_with(&cx, |w, _| w.hosts.fs.clone());
    let host = crate::lsp::Resolver::Host(fs);

    // Its target missing, under the root or outside it.
    assert_eq!(host.file(&on_host("inside.rs")), None);
    assert_eq!(host.file(&on_host("outside.rs")), None);
    // A file that doesn't exist yet, by its folder; one that does, itself.
    assert_eq!(host.file(&on_host("new.rs")), Some(on_host("new.rs")));
    assert_eq!(host.file(&on_host("there.rs")), Some(on_host("there.rs")));
}

#[gpui::test]
fn a_remote_windows_server_matching_an_extensions_grant_is_refused(cx: &mut TestAppContext) {
    // The user's rust-analyzer is spelled as an extension's server the user
    // allowed: that grant is for this machine's copy of the package, which
    // whatever the host has at its paths isn't.
    let package = tempfile::tempdir().unwrap();
    let package_dir = dunce::canonicalize(package.path()).unwrap();
    fs::write(package_dir.join("main.sh"), "echo granted\n").unwrap();
    let spec = ServerSpec {
        args: vec!["main.sh".into()],
        languages: vec!["rust".into()],
        ..ServerSpec::new("rust-analyzer", "/bin/sh")
    };
    // The user's settings, in their config folder.
    let config = tempfile::tempdir().unwrap();
    let mut s = opened_with(cx, true, |cx| {
        let server = crate::ExtensionServer {
            extension_id: "acme.rust".into(),
            extension_name: "Rust".into(),
            extension_version: "1.0.0".into(),
            extension_license: "MIT".into(),
            extension_dir: package_dir.clone(),
            spec,
        };
        cx.update(|cx| crate::set_extension_servers(cx, vec![server]));
        cx.run_until_parked();
        let asked = cx.update(|cx| crate::pending_extension_consents(cx));
        assert_eq!(asked.len(), 1, "{asked:#?}");
        cx.update(|cx| crate::grant_extension_server(cx, &asked[0]))
            .unwrap();
        cx.run_until_parked();
        let settings = "[lsp.servers.rust-analyzer]\ncommand = \"/bin/sh\"\nargs = [\"main.sh\"]\n";
        fs::write(
            config.path().join(fe_config::paths::SETTINGS_FILE),
            settings,
        )
        .unwrap();
        let config = config.path().to_owned();
        cx.update(|cx| cx.set_global(crate::open::ConfigDirOverride(Some(config))));
    });
    s.open_main();
    s.until("the server's refusal", |s| {
        (s.status()).is_some_and(|status| status.contains("this computer's copy"))
    });
    let spawned = s.host.spawned();
    let servers = (spawned.iter()).filter(|spec| spec.stdio.stdin == Pipe::Piped);
    assert_eq!(servers.count(), 0, "{spawned:?}");
    assert_eq!(s.app.0.load(Ordering::SeqCst), 0);
}

/// java-debug's jar, found on this machine, as the debugger would find it,
/// then a manager started and the jar found again: the bundles its jdtls
/// was handed at each.
fn java_bundles_handed(s: &mut Opened) -> [Option<Vec<PathBuf>>; 2] {
    let jar = s.root.join("java-debug.jar");
    fs::write(&jar, "").unwrap();
    let root = s.root.clone();
    let found = jar.clone();
    let workbench = s.workbench.clone();
    let started = s.cx.update(|_, cx| {
        workbench.update(cx, |w, cx| {
            let debugger = w.debugger(cx).expect("the window's debugger");
            debugger.update(cx, |debugger, _| {
                debugger.java.jar = Some(crate::debug_java::Jar::Found(found));
            });
            w.lsp_start_manager(root, cx);
            w.lsp_java_bundles()
        })
    });
    let updated = s.workbench.update(&mut s.cx, |w, _| {
        w.set_java_bundles(vec![jar]);
        w.lsp_java_bundles()
    });
    [started, updated]
}

#[gpui::test]
fn a_remote_windows_jdtls_gets_none_of_this_machines_java_debug_bundles(cx: &mut TestAppContext) {
    let mut s = opened(cx, true);
    assert_eq!(java_bundles_handed(&mut s), [None, None]);
}

#[gpui::test]
fn a_local_windows_jdtls_gets_java_debug_bundles(cx: &mut TestAppContext) {
    let mut s = opened(cx, false);
    let jar = Some(vec![s.root.join("java-debug.jar")]);
    assert_eq!(java_bundles_handed(&mut s), [jar.clone(), jar]);
}

/// The active editor's buffer, its version and its text.
fn active_buffer(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> (fe_buffer::BufferId, fe_buffer::Version, String) {
    workbench.read_with(cx, |w, cx| {
        let editor = w.active_editor(cx).expect("an editor");
        let buffer = editor.read(cx).model().buffer();
        (buffer.id(), buffer.version(), buffer.text().to_string())
    })
}

/// An edit replacing the first line's first character with "b".
fn replace_first() -> lsp_types::TextEdit {
    let start = lsp_types::Position::new(0, 0);
    let end = lsp_types::Position::new(0, 1);
    lsp_types::TextEdit {
        range: lsp_types::Range { start, end },
        new_text: "b".into(),
    }
}

#[gpui::test]
fn a_remote_windows_edit_of_an_open_file_on_its_host_applies(cx: &mut TestAppContext) {
    use super::remote_window::{Served, app, neon, on_host, window_on};

    // The file is the host's: there's no such path on this machine.
    let served = Served::new(&[("notes.txt", "a\n")]);
    super::trust_remote_roots_for_test();
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut cx) = window_on(&neon(&on_host("")), cx);
    workbench.update(&mut cx, |w, cx| w.set_root_trust(true, cx));
    let notes = on_host("notes.txt");
    // Read from the host, as remote_window's tests open a host's file.
    let fs = workbench.read_with(&cx, |w, _| w.hosts.fs.clone());
    let read = crate::loader::read_on(&*fs, notes.clone())
        .unwrap()
        .unwrap();
    let pane = workbench.read_with(&cx, |w, _| w.pane().clone());
    let model = fe_editor::EditorModel::new(read, Some(notes.clone()));
    pane.update(&mut cx, |pane, cx| pane.add(model, cx));
    let deadline = Instant::now() + Duration::from_secs(60);
    let (buffer, version, text) = loop {
        fe_test_support::park_then_draw(&mut cx);
        let (buffer, version, text) = active_buffer(&workbench, &mut cx);
        let resolved = workbench.read_with(&cx, |w, _| w.lsp_resolved(buffer, &notes));
        // Resolved on the host, and read from it.
        if resolved.as_ref() == Some(&notes) && text.starts_with('a') {
            break (buffer, version, text);
        }
        assert!(
            Instant::now() < deadline,
            "timed out: {resolved:?} {text:?} {buffer:?}"
        );
        std::thread::yield_now();
    };

    let edits = vec![fe_lsp::FileEdits::open(
        notes,
        buffer,
        version,
        vec![(0..1, "b".to_owned())],
    )];
    let applied = workbench.update(&mut cx, |w, cx| w.apply_file_edits(edits, cx));
    assert!(applied.is_ok(), "{applied:?}");
    let edited = format!("b{}", &text[1..]);
    assert_eq!(active_buffer(&workbench, &mut cx).2, edited);
}

#[gpui::test]
fn a_remote_windows_edit_of_a_closed_file_is_refused_whole(cx: &mut TestAppContext) {
    // This machine has the file at the host's path, which the edit mustn't
    // write, nor change the open file it also edits.
    let mut s = opened(cx, true);
    fs::write(s.root.join("src/lib.rs"), "a\n").unwrap();
    s.open_main();
    let (buffer, version, text) = active_buffer(&s.workbench, &mut s.cx);
    let edits = vec![
        fe_lsp::FileEdits::open(
            s.root.join("src/main.rs"),
            buffer,
            version,
            vec![(0..2, "pub fn".to_owned())],
        ),
        fe_lsp::FileEdits::closed(
            s.root.join("src/lib.rs"),
            vec![replace_first()],
            fe_lsp::PositionEncoding::Utf8,
        ),
    ];
    for by_user in [false, true] {
        let edits = edits.clone();
        let refused = s.workbench.update(&mut s.cx, |w, cx| match by_user {
            true => w.apply_user_file_edits(edits, cx),
            false => w.apply_file_edits(edits, cx),
        });
        let refused = refused.expect_err("refused");
        assert!(refused.contains("lib.rs"), "{refused}");
        assert_eq!(
            fs::read_to_string(s.root.join("src/lib.rs")).unwrap(),
            "a\n"
        );
        assert_eq!(active_buffer(&s.workbench, &mut s.cx).2, text);
    }
}

#[gpui::test]
fn a_remote_windows_file_operations_are_refused(cx: &mut TestAppContext) {
    use fe_lsp::{EditTarget, FileEdits};

    let mut s = opened(cx, true);
    let lib = s.root.join("src/lib.rs");
    fs::write(&lib, "a\n").unwrap();
    let new = s.root.join("src/new.rs");
    let renamed = s.root.join("src/renamed.rs");
    let operations = [
        FileEdits::entry(
            new.clone(),
            EditTarget::Create {
                overwrite: false,
                ignore_if_exists: false,
            },
            None,
        ),
        FileEdits::entry(
            lib.clone(),
            EditTarget::Rename {
                to: renamed.clone(),
                overwrite: false,
                ignore_if_exists: false,
            },
            None,
        ),
        FileEdits::entry(
            lib.clone(),
            EditTarget::Delete {
                recursive: false,
                ignore_if_not_exists: false,
            },
            None,
        ),
    ];
    for operation in operations {
        let applied = s
            .workbench
            .update(&mut s.cx, |w, cx| w.apply_file_edits(vec![operation], cx));
        assert!(applied.is_err(), "{applied:?}");
        assert!(!new.exists());
        assert!(!renamed.exists());
        assert_eq!(fs::read_to_string(&lib).unwrap(), "a\n");
    }
}
