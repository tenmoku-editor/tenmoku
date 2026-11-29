//! Programs start through the window's `ProcessHost` (T428, D § 5): a
//! wrapper that records every spawn sees a run, a test run, a build, a test
//! lens's `cargo metadata` and a notebook kernel go through it, and a run
//! in an untrusted folder start nothing there.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use fe_buffer::Buffer;
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use fe_host::{ProcSpec, ProcessExit, ProcessHost, ProcessIo};
use gpui::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{
    Launch, Workbench,
    run_process::{LineSink, Refused, RunProcess, RunSpec, RunUpdate, Stream},
    runs::{RunEnd, RunKind, Runs},
    task_commands::TestFiles,
    tests::{Disk, open_with_hosts, posix_sh},
};

/// What runs after a recorded program's [`ProcessExit::wait`] returns.
type AfterWait = Arc<dyn Fn() + Send + Sync>;

/// The spawns a [`Spawns`] has seen, and a wakeup for each.
#[derive(Default)]
struct Seen {
    specs: Mutex<Vec<ProcSpec>>,
    changed: Condvar,
}

/// A process host that records every spawn, then starts it on `inner`, or
/// with none fails it as unsupported: no program runs.
#[derive(Clone)]
pub(super) struct Spawns {
    inner: Option<Arc<dyn ProcessHost>>,
    seen: Arc<Seen>,
    after_wait: Option<AfterWait>,
}

impl Spawns {
    /// Recording, then starting each on this machine, as a local window does.
    pub(super) fn local() -> Self {
        Self {
            inner: Some(crate::local_hosts().process),
            seen: Arc::default(),
            after_wait: None,
        }
    }

    /// Recording, and starting nothing.
    fn refusing() -> Self {
        Self {
            inner: None,
            ..Self::local()
        }
    }

    /// [`Self::local`], running `after` once each program's wait has
    /// returned: between a read of its output and what's made of it.
    pub(super) fn after_wait(after: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            after_wait: Some(Arc::new(after)),
            ..Self::local()
        }
    }

    /// The programs and arguments spawned so far, oldest first.
    pub(super) fn argv(&self) -> Vec<Vec<OsString>> {
        let specs = self.seen.specs.lock().unwrap();
        (specs.iter())
            .map(|spec| std::iter::once(spec.program.clone()).chain(spec.args.clone()))
            .map(Iterator::collect)
            .collect()
    }

    /// Waits up to a minute, `pump`ing the app between looks, for a spawn
    /// of `program` with `arg`.
    fn wait_for(&self, program: &str, arg: &str, mut pump: impl FnMut()) -> Vec<OsString> {
        let give_up = Instant::now() + Duration::from_secs(60);
        loop {
            pump();
            let found = (self.argv().into_iter())
                .find(|argv| argv[0] == OsStr::new(program) && argv.iter().any(|a| a == arg));
            if let Some(argv) = found {
                return argv;
            }
            assert!(Instant::now() < give_up, "no spawn of {program} {arg}");
            let specs = self.seen.specs.lock().unwrap();
            // Woken by the next spawn; the app's own work is pumped between.
            drop(
                self.seen
                    .changed
                    .wait_timeout(specs, Duration::from_millis(5)),
            );
        }
    }
}

impl ProcessHost for Spawns {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        self.seen.specs.lock().unwrap().push(spec.clone());
        self.seen.changed.notify_all();
        let mut io = match &self.inner {
            Some(inner) => inner.spawn(spec)?,
            None => return Err(io::ErrorKind::Unsupported.into()),
        };
        if let Some(after) = &self.after_wait {
            io.exited = Box::new(AfterExit {
                inner: io.exited,
                after: after.clone(),
            });
        }
        Ok(io)
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        self.inner.as_ref()?.which(program)
    }

    fn login_path(&self) -> Option<OsString> {
        self.inner.as_ref()?.login_path()
    }
}

/// A program's exit that runs `after` once its wait has returned.
struct AfterExit {
    inner: Box<dyn ProcessExit>,
    after: AfterWait,
}

impl ProcessExit for AfterExit {
    fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        self.inner.try_wait()
    }

    fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        let status = self.inner.wait();
        (self.after)();
        status
    }

    fn kill(&mut self) -> io::Result<std::process::ExitStatus> {
        self.inner.kill()
    }

    fn cancel_within(&mut self, grace: Duration) -> io::Result<std::process::ExitStatus> {
        self.inner.cancel_within(grace)
    }
}

/// A sink that keeps nothing.
struct Ignore;

impl LineSink for Ignore {
    fn line(&mut self, _: Stream, _: &str, _: Duration) -> Vec<RunUpdate> {
        Vec::new()
    }
}

const LIB: &str = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n";

/// A trusted workbench on package `p`, showing its `src/lib.rs`, whose
/// programs start through `spawns`.
fn project<'a>(
    cx: &'a mut TestAppContext,
    spawns: &Spawns,
) -> (
    Entity<Workbench>,
    &'a mut VisualTestContext,
    tempfile::TempDir,
) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"p\"\n").unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    let path = dir.path().join("src/lib.rs");
    fs::write(&path, LIB).unwrap();
    let settings = fe_config::project_settings_path(dir.path());
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, "[lsp.servers.rust-analyzer]\nenabled = false\n").unwrap();
    let launch = Launch {
        root: Some(dir.path().to_owned()),
        file: Some((path, Some(Buffer::new(LIB).into()))),
    };
    cx.update(|cx| cx.set_global(TestFiles(Arc::new(Disk))));
    let mut hosts = crate::local_hosts();
    hosts.process = Arc::new(spawns.clone());
    let (workbench, cx, _) = open_with_hosts(cx, launch, hosts);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    (workbench, cx, dir)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

fn run(id: &str, cx: &mut VisualTestContext) {
    let context = ContextStack::new().with(ContextFrame::new("workbench"));
    let run = RunCommand(Invocation::of(id).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

#[gpui::test]
fn a_test_run_spawns_through_the_windows_host(cx: &mut TestAppContext) {
    let spawns = Spawns::refusing();
    let (_workbench, cx, _dir) = project(cx, &spawns);
    run("runs.test_file", cx);
    let argv = spawns.wait_for("cargo", "test", || draw(cx));
    assert!(argv.iter().any(|arg| arg == "--lib"), "{argv:?}");
}

#[gpui::test]
fn a_build_spawns_through_the_windows_host(cx: &mut TestAppContext) {
    let spawns = Spawns::refusing();
    let (_workbench, cx, _dir) = project(cx, &spawns);
    run("runs.build", cx);
    spawns.wait_for("cargo", "build", || draw(cx));
}

#[gpui::test]
fn a_test_lens_reads_its_targets_through_the_windows_host(cx: &mut TestAppContext) {
    let spawns = Spawns::refusing();
    let (_workbench, cx, _dir) = project(cx, &spawns);
    spawns.wait_for("cargo", "metadata", || draw(cx));
}

/// The workbench's runs, with trust decisions kept in memory, and a folder
/// to run in, trusted if `trusted`.
fn runs(cx: &mut TestAppContext, trusted: bool) -> (Entity<Runs>, tempfile::TempDir) {
    cx.executor().allow_parking();
    cx.update(kiln_shell::trust::init);
    let dir = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(dir.path()).unwrap();
    cx.update(|cx| kiln_shell::trust::decide(&folder, trusted, cx));
    (cx.new(|_| Runs::default()), dir)
}

fn sh(script: &str, cwd: &Path) -> RunSpec {
    RunSpec {
        kind: RunKind::Test,
        title: "sh".to_owned(),
        program: posix_sh().into(),
        args: vec!["-c".into(), script.into()],
        cwd: cwd.to_owned(),
        env: Vec::new(),
        merged: true,
    }
}

#[gpui::test]
async fn a_run_spawns_through_its_host(cx: &mut TestAppContext) {
    let (runs, dir) = runs(cx, true);
    let spawns = Spawns::local();
    let host: Arc<dyn ProcessHost> = Arc::new(spawns.clone());
    let spec = sh("exit 4", dir.path());
    let process = cx
        .update(|cx| RunProcess::start(spec, Ignore, runs, host, cx))
        .await
        .unwrap();
    let give_up = Instant::now() + Duration::from_secs(60);
    while process.read_with(cx, |process, _| process.end()).is_none() {
        assert!(Instant::now() < give_up, "the run didn't end");
        cx.run_until_parked();
        let specs = spawns.seen.specs.lock().unwrap();
        drop(
            spawns
                .seen
                .changed
                .wait_timeout(specs, Duration::from_millis(5)),
        );
    }
    let end = process.read_with(cx, |process, _| process.end());
    assert_eq!(end, Some(RunEnd::Failed { code: Some(4) }));
    let argv = spawns.argv();
    assert_eq!(argv.len(), 1);
    assert_eq!(argv[0][1..], ["-c", "exit 4"].map(OsString::from));
}

#[gpui::test]
async fn a_run_in_an_untrusted_folder_spawns_nothing(cx: &mut TestAppContext) {
    let (runs, dir) = runs(cx, false);
    let spawns = Spawns::local();
    let host: Arc<dyn ProcessHost> = Arc::new(spawns.clone());
    let spec = sh("exit 0", dir.path());
    let started = cx
        .update(|cx| RunProcess::start(spec, Ignore, runs, host, cx))
        .await;
    assert!(matches!(started, Err(Refused::Untrusted(_))));
    assert!(spawns.argv().is_empty());
}

#[cfg(unix)]
#[test]
fn a_notebook_kernel_spawns_through_its_host() {
    use crate::notebook_kernel::{Kernel, KernelEvent, KernelSpec, TrustedFolder, write_script};

    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let file = root.join("nb.py");
    fs::write(&file, "# %%\n").unwrap();
    let script = write_script(&root.join("state")).unwrap();
    let python = fe_dap::registry::python_interpreter(&root, None, Path::is_file);
    let spec = KernelSpec {
        python: python.clone(),
        cwd: TrustedFolder::check(&root, |_| Some(true)).unwrap(),
        file,
        script: script.clone(),
        env: Vec::new(),
    };
    let spawns = Spawns::local();
    let mut kernel = Kernel::start(spec, &spawns).expect("python3 on the PATH starts");
    let ready = kernel.events().recv_blocking().unwrap();
    assert!(matches!(ready, KernelEvent::Ready { .. }), "{ready:?}");
    kernel.shutdown();
    let argv = spawns.argv();
    assert_eq!(argv.len(), 1);
    assert_eq!(argv[0][0], python.into_os_string());
    assert_eq!(argv[0][2], script.into_os_string());
}
