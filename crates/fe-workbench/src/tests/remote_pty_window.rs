//! A remote window's terminals and tasks (T2063, remote 7a; D § 5 and
//! design § 5 of the remote development decision): they open through the
//! window's pty host, in the project folder on the host, with the host
//! user's login shell and the environment Tenmoku's shell integration
//! needs, and a task runs there as it would locally. This machine checks
//! none of the host's paths.
//!
//! The project root is a path this machine hasn't. The window's pty host
//! records each open, then runs it here in a folder standing in for the
//! host's (`/bin/sh` standing in for the host user's login shell), so the
//! session starts as a remote one would.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme};
use fe_host::{PtyIo, PtySize};
use fe_terminal_view::{LocalPty, PtyHost, TerminalView};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::task_defs::{Source, Task, TaskCommand};
use crate::terminal_panel::terminal_tabs_tests::{draw, sessions, started, toggle};
use crate::{Launch, Workbench};

/// The project's folder on the host: nowhere on this machine.
const ROOT: &str = "/tenmoku-remote-test-host/home/me/app";

/// One open the window asked of its pty host.
#[derive(Clone, Debug)]
struct Opened {
    shell: Option<(String, Vec<String>)>,
    cwd: PathBuf,
    env: HashMap<String, String>,
}

/// The host: records each open, and runs it in `here`, standing in for
/// [`ROOT`].
struct Host {
    here: PathBuf,
    opened: Arc<Mutex<Vec<Opened>>>,
}

impl PtyHost for Host {
    fn open(
        &self,
        shell: Option<(String, Vec<String>)>,
        cwd: &Path,
        env: HashMap<String, String>,
        size: PtySize,
    ) -> io::Result<PtyIo> {
        self.opened.lock().unwrap().push(Opened {
            shell: shell.clone(),
            cwd: cwd.to_owned(),
            env: env.clone(),
        });
        let rel = cwd
            .strip_prefix(ROOT)
            .map_err(|_| io::ErrorKind::NotFound)?;
        LocalPty.open(stand_in(shell), &self.here.join(rel), env, size)
    }
}

/// What runs here for what the host was asked: `/bin/sh` for its login shell
/// and for `/bin/sh -c line`. Windows has no `/bin/sh`, so there the shell
/// is `%ComSpec%` (`/C line` for a line) or `LocalPty`'s default.
fn stand_in(shell: Option<(String, Vec<String>)>) -> Option<(String, Vec<String>)> {
    if cfg!(windows) {
        let comspec = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_owned());
        return match shell {
            None => None,
            Some((_, args)) => match args.as_slice() {
                [flag, line] if flag == "-c" => {
                    Some((comspec, vec!["/C".to_owned(), line.clone()]))
                }
                _ => Some((comspec, Vec::new())),
            },
        };
    }
    shell.or_else(|| Some(("/bin/sh".to_owned(), Vec::new())))
}

/// A window on [`ROOT`] at the ssh host `neon`, over this machine's hosts
/// but for its ptys, which [`Host`] opens.
fn opened(
    cx: &mut TestAppContext,
) -> (
    Entity<Workbench>,
    &mut VisualTestContext,
    Arc<Mutex<Vec<Opened>>>,
    tempfile::TempDir,
) {
    // Tasks run only in a trusted root (D § 9), so this window's remote root
    // takes the trust `set_root_trust` gives it.
    super::trust_remote_roots_for_test();
    // The pty's threads wake the terminal's event task.
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let here = dunce::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(here.join("sub")).unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let pty = Host {
        here,
        opened: recorded.clone(),
    };
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let location = ProjectLocation::parse(&format!("ssh://neon{ROOT}")).unwrap();
    let launch = Launch {
        root: Some(PathBuf::from(ROOT)),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        let mut hosts = crate::local_hosts();
        hosts.pty = Arc::new(pty);
        Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
    });
    // Tasks run only in a trusted root (D § 9).
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(cx);
    assert!(workbench.read_with(cx, |workbench, _| workbench.root_trusted()));
    (workbench, cx, recorded, dir)
}

fn task(command: TaskCommand, cwd: &str) -> Task {
    Task {
        label: "build".to_owned(),
        command,
        cwd: PathBuf::from(cwd),
        env: BTreeMap::from([("BUILD_MODE".to_owned(), "fast".to_owned())]),
        group: None,
        default: false,
        source: Source::File,
        problem_matcher: None,
        ports: Vec::new(),
    }
}

fn run_task(workbench: &Entity<Workbench>, task: Task, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| workbench.run_task(task, window, cx));
    });
    draw(cx);
}

fn last(recorded: &Mutex<Vec<Opened>>) -> Opened {
    let opened = recorded.lock().unwrap();
    opened.last().cloned().expect("the pty host opened a pty")
}

/// What a terminal session adds for Tenmoku's shell integration, which
/// the host's shell gets as a local one does.
fn assert_integration(env: &HashMap<String, String>) {
    assert_eq!(env.get("TERM_PROGRAM").map(String::as_str), Some("tenmoku"));
    assert_eq!(env.get("TERM").map(String::as_str), Some("xterm-256color"));
}

fn the_view(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<TerminalView> {
    sessions(workbench, cx).last().cloned().expect("a session")
}

#[gpui::test]
fn a_remote_windows_terminal_runs_the_hosts_login_shell_in_the_project_folder(
    cx: &mut TestAppContext,
) {
    let (workbench, cx, recorded, _dir) = opened(cx);
    // A shell this machine has, as the `terminal.shell` setting names one:
    // not the host's to run.
    let terminal = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    terminal.update(cx, |terminal, _| terminal.set_shell("/bin/zsh", &[]));
    toggle(cx);
    let view = the_view(&workbench, cx);
    started(&view, cx);

    let opened = last(&recorded);
    assert_eq!(opened.shell, None, "the host user's login shell");
    assert_eq!(opened.cwd, Path::new(ROOT));
    assert_integration(&opened.env);
}

#[gpui::test]
fn a_remote_windows_shell_task_runs_on_the_host_in_its_folder(cx: &mut TestAppContext) {
    let (workbench, cx, recorded, _dir) = opened(cx);
    let cwd = format!("{ROOT}/sub");
    run_task(
        &workbench,
        task(TaskCommand::Shell("make all".into()), &cwd),
        cx,
    );
    let view = the_view(&workbench, cx);
    started(&view, cx);

    let opened = last(&recorded);
    let line = (
        "/bin/sh".to_owned(),
        vec!["-c".to_owned(), "make all".to_owned()],
    );
    assert_eq!(
        opened.shell,
        Some(line),
        "as locally: sh -c, not the login shell"
    );
    assert_eq!(opened.cwd, Path::new(&cwd));
    assert_eq!(
        opened.env.get("BUILD_MODE").map(String::as_str),
        Some("fast")
    );
    assert_integration(&opened.env);
}

#[gpui::test]
fn a_remote_windows_program_task_runs_its_argv_on_the_host(cx: &mut TestAppContext) {
    let (workbench, cx, recorded, _dir) = opened(cx);
    let argv = ["echo", "built"].map(str::to_owned).to_vec();
    run_task(&workbench, task(TaskCommand::Argv(argv), ROOT), cx);
    let view = the_view(&workbench, cx);
    started(&view, cx);

    let opened = last(&recorded);
    let program = ("echo".to_owned(), vec!["built".to_owned()]);
    assert_eq!(opened.shell, Some(program));
    assert_eq!(opened.cwd, Path::new(ROOT));
}
