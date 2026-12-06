//! Trust in a remote window (docs/decisions/j8wvgszah0-remote-development.md
//! § 9, docs/designs/remote-development.md § 8): per folder per host. The
//! first open of a remote folder asks with the host in the question,
//! connecting decides nothing, Trust Folder and Don't Trust Folder decide
//! for the folder on its host, a local or another host's decision never
//! counts, and a remote root is never a plugin's.
//!
//! The windows are on `ssh://neon/…` over this machine's hosts, so a
//! temporary folder stands in for the host's.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorSettings, EditorTheme, commands::RunCommand};
use fe_host::{
    DirEntry, DiskStamp, FsHost, HostSet, ProjectLocation, Stat, WriteError, WriteExpect,
};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::{
    layout::LocationKey,
    trust::{Trust, TrustStore, canonical},
};

use crate::{
    Launch, Workbench,
    notebook::NotebookOp,
    notebook_tests::until,
    tests::{draw, toasts},
    trust::{retry_delay, set_trust_file},
};

const QUESTION: &str = "Trust the folder app on neon?";
const PLUGINS: &str = "Plugins from this project aren't loaded in remote windows.";
const KERNELS: &str = "Notebook kernels don't run in remote windows yet.";

/// A folder `app` in a temporary directory, by its canonical path, and the
/// trust file under another, empty.
struct Fixture {
    app: PathBuf,
    file: PathBuf,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

impl Fixture {
    fn new(cx: &mut TestAppContext) -> Self {
        let (projects, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let app = canonical(projects.path()).join("app");
        std::fs::create_dir_all(app.join("sub")).unwrap();
        let file = state.path().join("trust.toml");
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        Self {
            app,
            file,
            _dirs: (projects, state),
        }
    }

    /// The trust file, with `decisions` made in it, loaded as the app's.
    fn load(&self, decisions: &[(LocationKey, bool)], cx: &mut TestAppContext) {
        let mut store = TrustStore::load(&self.file);
        for (folder, trusted) in decisions {
            store.set_location(folder, *trusted).unwrap();
        }
        let file = self.file.clone();
        cx.update(|cx| set_trust_file(cx, file));
    }

    /// The trust file as it is now.
    fn store(&self) -> TrustStore {
        TrustStore::load(&self.file)
    }

    /// `ssh://<host><path>`.
    fn on(host: &str, path: &Path) -> LocationKey {
        LocationKey::Remote(format!("ssh://{host}{}", path.display()))
    }

    fn neon_app(&self) -> LocationKey {
        Self::on("neon", &self.app)
    }
}

/// A window on `ssh://<host><root>`, its hosts this machine's.
fn remote_window(
    host: &str,
    root: &Path,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, VisualTestContext) {
    remote_window_over(host, root, crate::local_hosts(), cx)
}

/// A window on `ssh://<host><root>` over `hosts`.
fn remote_window_over(
    host: &str,
    root: &Path,
    hosts: HostSet,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, VisualTestContext) {
    let location = ProjectLocation::parse(&format!("ssh://{host}{}", root.display())).unwrap();
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(*window, cx);
    (workbench, cx)
}

fn trusted(workbench: &Entity<Workbench>, cx: &VisualTestContext) -> bool {
    workbench.read_with(cx, |workbench, _| workbench.root_trusted())
}

/// Dispatches `command` as a key or menu item would.
fn run(command: &str, workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let run = RunCommand(
        Invocation::of(command)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| {
        window.focus(&workbench.focus_handle(cx), cx);
        window.dispatch_action(Box::new(run), cx)
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_remote_folders_first_open_asks_with_its_host_in_the_question(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[], cx);
    let (_workbench, _window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    let (question, detail) = cx.pending_prompt().expect("a prompt");
    assert_eq!(question, QUESTION);
    assert!(detail.contains("neon"), "{detail}");
    assert!(
        detail.contains(&fixture.app.display().to_string()),
        "{detail}"
    );
}

#[gpui::test]
fn the_remote_prompt_says_the_projects_plugins_arent_loaded(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[], cx);
    let (_workbench, _window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    let (_, detail) = cx.pending_prompt().expect("a prompt");
    assert!(detail.contains(PLUGINS), "{detail}");
    assert_eq!(crate::trust::remote_plugins_notice(), PLUGINS);
}

#[gpui::test]
fn opening_a_remote_folder_trusts_nothing_until_answered(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[], cx);
    let (workbench, window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    assert!(!trusted(&workbench, &window));
    let store = fixture.store();
    for folder in [
        fixture.neon_app(),
        LocationKey::Remote("ssh://neon/".into()),
        LocationKey::Local(fixture.app.clone()),
    ] {
        assert_eq!(
            store.trust_of_location(&folder),
            Trust::Undecided,
            "{folder:?}"
        );
    }
}

#[gpui::test]
fn trust_folder_in_the_prompt_trusts_the_folder_on_its_host_only(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[], cx);
    let (workbench, window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Trust Folder");
    cx.run_until_parked();
    assert!(trusted(&workbench, &window));
    let store = fixture.store();
    assert_eq!(store.decided_location(&fixture.neon_app()), Some(true));
    assert_eq!(store.trust_of(&fixture.app), Trust::Undecided);
    let other = Fixture::on("box", &fixture.app);
    assert_eq!(store.trust_of_location(&other), Trust::Undecided);
}

#[gpui::test]
fn dont_trust_in_the_prompt_keeps_a_remote_window_restricted(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[], cx);
    let (workbench, window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Don't Trust");
    cx.run_until_parked();
    assert!(!trusted(&workbench, &window));
    assert_eq!(
        fixture.store().decided_location(&fixture.neon_app()),
        Some(false)
    );
}

#[gpui::test]
fn a_local_decision_for_the_same_path_never_trusts_a_remote_window(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[(LocationKey::Local(fixture.app.clone()), true)], cx);
    let (workbench, window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert_eq!(
        cx.pending_prompt().map(|(question, _)| question).as_deref(),
        Some(QUESTION)
    );
    assert!(!trusted(&workbench, &window));
}

#[gpui::test]
fn another_hosts_decision_never_trusts_a_remote_window(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[(Fixture::on("box", &fixture.app), true)], cx);
    let (workbench, window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    assert!(!trusted(&workbench, &window));
}

#[gpui::test]
fn a_trusted_ancestor_on_its_host_trusts_a_remote_window_unasked(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    let parent = fixture.app.parent().unwrap().to_owned();
    fixture.load(&[(Fixture::on("neon", &parent), true)], cx);
    let (workbench, window) = remote_window("neon", &fixture.app.join("sub"), cx);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(trusted(&workbench, &window));
}

#[gpui::test]
fn trust_and_untrust_folder_decide_for_the_remote_folder(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[(fixture.neon_app(), false)], cx);
    let (workbench, mut window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(!trusted(&workbench, &window));

    run("workbench.trust_folder", &workbench, &mut window);
    assert!(trusted(&workbench, &window));
    assert_eq!(
        fixture.store().decided_location(&fixture.neon_app()),
        Some(true)
    );
    assert_eq!(fixture.store().decided(&fixture.app), None);

    run("workbench.untrust_folder", &workbench, &mut window);
    assert!(!trusted(&workbench, &window));
    assert_eq!(
        fixture.store().decided_location(&fixture.neon_app()),
        Some(false)
    );
}

#[gpui::test]
fn a_remote_windows_folders_are_asked_about_on_its_host(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    let local = fixture.app.join("sub");
    fixture.load(
        &[
            (fixture.neon_app(), true),
            (LocationKey::Local(local.clone()), false),
        ],
        cx,
    );
    let (workbench, mut window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    // What a notebook kernel's folders and a language server's marker
    // roots are checked with: the host's decisions, not this machine's.
    let (remote, here) = window.update(|_, cx| {
        let keys = workbench.read(cx).trust_keys();
        (
            keys.decided(&local, cx),
            crate::trust::TrustKeys::local().decided(&local, cx),
        )
    });
    assert_eq!(remote, Some(true));
    assert_eq!(here, Some(false));
    let snapshot = window.update(|_, cx| workbench.read(cx).trust_keys().decisions(cx));
    assert_eq!(snapshot(&local), Some(true));
    assert_eq!(snapshot(Path::new("/elsewhere")), None);
}

#[gpui::test]
fn a_trusted_remote_root_is_never_a_plugins_root(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[(fixture.neon_app(), true)], cx);
    let (workbench, window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(trusted(&workbench, &window));
    let roots = cx.update(|cx| crate::plugin_host::open_roots(cx));
    assert_eq!(roots, vec![(fixture.app.clone(), false)]);
}

/// The restricted-mode notices among `workbench`'s toasts.
fn restricted(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    (toasts(workbench, cx).into_iter())
        .filter(|toast| toast.starts_with("Restricted mode:"))
        .collect()
}

#[gpui::test]
fn a_remembered_untrusted_remote_folder_shows_the_restricted_notice(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[(fixture.neon_app(), false)], cx);
    let (workbench, mut window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    let notices = restricted(&workbench, &mut window);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("on neon"), "{}", notices[0]);
    assert!(notices[0].ends_with(PLUGINS), "{}", notices[0]);
}

#[gpui::test]
fn dont_trust_shows_the_restricted_notice(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[], cx);
    let (workbench, mut window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(restricted(&workbench, &mut window).is_empty());
    cx.simulate_prompt_answer("Don't Trust");
    cx.run_until_parked();
    let notices = restricted(&workbench, &mut window);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].ends_with(PLUGINS), "{}", notices[0]);
}

#[gpui::test]
fn a_trusted_remote_folder_shows_no_restricted_notice(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    fixture.load(&[(fixture.neon_app(), true)], cx);
    let (workbench, mut window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(restricted(&workbench, &mut window).is_empty());
}

#[gpui::test]
fn no_notebook_kernel_runs_in_a_trusted_remote_window(cx: &mut TestAppContext) {
    // Python's syntax loads on threads of its own.
    cx.executor().allow_parking();
    let fixture = Fixture::new(cx);
    let path = fixture.app.join("cells.py");
    std::fs::write(&path, "# %%\nprint(1)\n").unwrap();
    fixture.load(&[(fixture.neon_app(), true)], cx);
    let (workbench, mut window) = remote_window("neon", &fixture.app, cx);
    cx.run_until_parked();
    assert!(trusted(&workbench, &window));
    let pane = workbench.read_with(&window, |workbench, _| workbench.pane().clone());
    // The refusal's toast shows in the active window.
    window.update(|window, cx| {
        window.activate_window();
        pane.update(cx, |pane, cx| pane.open(path, window, cx))
    });
    draw(&mut window);
    let editor = pane.read_with(&window, |pane, _| pane.active_editor().cloned().unwrap());
    until(&mut window, "Python's syntax", |cx| {
        editor.read_with(cx, |editor, _| editor.syntax().is_some())
    });
    for op in [
        NotebookOp::RunCell,
        NotebookOp::RunAll,
        NotebookOp::Interrupt,
        NotebookOp::RestartKernel,
    ] {
        workbench.update(&mut window, |workbench, cx| {
            workbench.notebook(op, Some(0), cx)
        });
        draw(&mut window);
        let refused = toasts(&workbench, &mut window);
        assert!(
            refused.iter().any(|toast| toast == KERNELS),
            "{op:?}: {refused:?}"
        );
    }
}

/// This machine's files, as a host's that can't resolve a path while
/// `down` (its link is lost, say); the resolutions asked for, counted.
struct Flaky {
    inner: Arc<dyn FsHost>,
    down: Arc<AtomicBool>,
    asked: Arc<AtomicUsize>,
}

impl FsHost for Flaky {
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        self.inner.read(path)
    }

    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError> {
        self.inner.write_atomic(path, bytes, expect)
    }

    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        self.inner.stat(path)
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.inner.list_dir(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        match self.down.load(Ordering::SeqCst) {
            true => Err(io::ErrorKind::NotConnected.into()),
            false => self.inner.canonicalize(path),
        }
    }
}

/// A window on `ssh://neon<root>` whose host can't resolve a path while
/// the flag returned is set, which it is at first, and the count of
/// resolutions asked for.
fn flaky_window(
    root: &Path,
    cx: &mut TestAppContext,
) -> (
    Entity<Workbench>,
    VisualTestContext,
    Arc<AtomicBool>,
    Arc<AtomicUsize>,
) {
    let (down, asked) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicUsize::new(0)),
    );
    let mut hosts = crate::local_hosts();
    hosts.fs = Arc::new(Flaky {
        inner: hosts.fs.clone(),
        down: down.clone(),
        asked: asked.clone(),
    });
    let (workbench, window) = remote_window_over("neon", root, hosts, cx);
    (workbench, window, down, asked)
}

#[gpui::test]
fn a_root_its_host_cant_resolve_is_untrusted_under_a_trusted_ancestor(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    let parent = fixture.app.parent().unwrap().to_owned();
    fixture.load(&[(Fixture::on("neon", &parent), true)], cx);
    let (workbench, window, _down, _) = flaky_window(&fixture.app, cx);
    cx.run_until_parked();
    assert!(!trusted(&workbench, &window));
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn a_failed_resolution_is_retried_until_the_host_answers(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    let parent = fixture.app.parent().unwrap().to_owned();
    fixture.load(&[(Fixture::on("neon", &parent), true)], cx);
    let (workbench, window, down, asked) = flaky_window(&fixture.app, cx);
    cx.run_until_parked();
    assert!(!trusted(&workbench, &window));
    let first = asked.load(Ordering::SeqCst);
    // Still failing at the first retry: still untrusted.
    cx.executor().advance_clock(retry_delay(1));
    cx.run_until_parked();
    assert!(asked.load(Ordering::SeqCst) > first, "retried");
    assert!(!trusted(&workbench, &window));
    // The host answers at the next.
    down.store(false, Ordering::SeqCst);
    cx.executor().advance_clock(retry_delay(2));
    cx.run_until_parked();
    assert!(trusted(&workbench, &window));
}

#[gpui::test]
#[cfg(unix)]
fn a_retried_resolution_finds_a_links_target_outside_the_trusted_ancestor(cx: &mut TestAppContext) {
    let fixture = Fixture::new(cx);
    let parent = fixture.app.parent().unwrap().to_owned();
    let trusted_dir = parent.join("trusted");
    std::fs::create_dir(&trusted_dir).unwrap();
    // `trusted/app` is a link to `app`, outside `trusted`.
    let link = trusted_dir.join("app");
    std::os::unix::fs::symlink(&fixture.app, &link).unwrap();
    fixture.load(&[(Fixture::on("neon", &trusted_dir), true)], cx);
    let (workbench, window, down, _) = flaky_window(&link, cx);
    cx.run_until_parked();
    assert!(!trusted(&workbench, &window));
    down.store(false, Ordering::SeqCst);
    cx.executor().advance_clock(retry_delay(1));
    cx.run_until_parked();
    // Asked about as the folder it is, which no decision covers.
    let (question, detail) = cx.pending_prompt().expect("a prompt");
    assert_eq!(question, QUESTION);
    assert!(
        detail.contains(&fixture.app.display().to_string()),
        "{detail}"
    );
    assert!(!trusted(&workbench, &window));
}

#[test]
fn retries_back_off_to_half_a_minute() {
    let delays: Vec<u64> = (1..=9).map(|n| retry_delay(n).as_millis() as u64).collect();
    assert_eq!(
        delays,
        [500, 1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]
    );
}
