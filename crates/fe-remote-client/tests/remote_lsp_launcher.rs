//! `RemoteLauncher` (D § 5): fe-lsp's launcher over a `RemoteHost`, whose
//! tenmoku-server session runs in this process. A language server is the
//! host's program, and its `ServerIo` is that program's channel; `finds`
//! asks the host. fe-lsp's fake server answers through a program on the
//! host that relays its stdio to it by two FIFOs in the root. Every test
//! runs under a watchdog; none sleeps.

#![cfg(unix)]

mod common;

use fe_host::{LocalProcess, LoginShell, ProcSpec, ProcessExit, ProcessHost, ProcessIo};
use fe_lsp::fake::{FakeServer, Script};
use fe_lsp::{
    ExitInfo, LaunchCancel, LspEvent, LspManager, ServerIo, ServerLauncher, ServerSpec,
    ServerStatus,
};
use fe_remote_client::{Conn, RemoteHost, RemoteLauncher};
use fe_remote_proto::testing::watchdog;
use futures::{AsyncReadExt as _, AsyncWriteExt as _};
use std::ffi::{OsStr, OsString};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tenmoku_server::Hosts;

/// Each way: every call takes a round trip.
const ONE_WAY: Duration = Duration::from_millis(2);

/// How long an event may take: the watchdog ends a test that hangs.
const WAIT: Duration = Duration::from_secs(30);

fn served(hosts: Hosts) -> RemoteHost {
    RemoteHost::new(Conn::new(common::Served::new(hosts, ONE_WAY).connection))
}

fn launcher(remote: RemoteHost) -> RemoteLauncher {
    RemoteLauncher::new(Arc::new(remote.clone()), Arc::new(remote))
}

/// A folder of this machine's, which is the host's too.
fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

fn executable(path: &Path, script: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, script).unwrap();
    common::set_mode(path, 0o755);
}

/// A login shell whose `PATH` is `dir`, finding the files there.
struct Login(PathBuf);

impl LoginShell for Login {
    fn path(&self) -> Option<OsString> {
        Some(self.0.clone().into_os_string())
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        Some(self.0.join(program)).filter(|file| file.is_file())
    }
}

/// A host whose login `PATH` is `dir`.
fn logged_in(dir: &Path) -> RemoteHost {
    served(Hosts {
        process: Arc::new(LocalProcess::with_login_shell(Arc::new(Login(
            dir.to_owned(),
        )))),
        ..Hosts::local()
    })
}

fn spec(command: &str, args: &[&str]) -> ServerSpec {
    let mut spec = ServerSpec::new("remote", command);
    spec.args = args.iter().map(|&arg| arg.to_owned()).collect();
    spec
}

/// The first `n` bytes a server wrote, and how it exited: its process is
/// held until it has, as dropping it would kill it.
fn output_and_exit(io: ServerIo, n: usize) -> (String, ExitInfo) {
    let ServerIo {
        mut output,
        mut process,
        ..
    } = io;
    let said = read(&mut output, n);
    (said, async_io::block_on(process.exited()))
}

/// Exited of itself, with status 0.
const DONE: ExitInfo = ExitInfo {
    code: Some(0),
    signal: None,
};

/// Reads `n` bytes of `stream`.
fn read(stream: &mut (impl futures::AsyncRead + Unpin), n: usize) -> String {
    let mut bytes = vec![0; n];
    async_io::block_on(stream.read_exact(&mut bytes)).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn the_servers_io_is_its_programs_channel_on_the_host() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let mut spec = spec(
        "/bin/sh",
        &[
            "-c",
            r#"printf '%s|' "$(pwd -P)" "$FE_TEST"; printf oops >&2; exec cat"#,
        ],
    );
    spec.env = vec![("FE_TEST".into(), "from the spec".into())];
    let ServerIo {
        mut input,
        mut output,
        stderr,
        process,
    } = launcher(served(Hosts::local()))
        .launch(&spec, &root, &LaunchCancel::new())
        .unwrap();

    let said = format!("{}|from the spec|", root.display());
    assert_eq!(read(&mut output, said.len()), said);
    assert_eq!(read(&mut stderr.unwrap(), 4), "oops");
    async_io::block_on(async {
        input.write_all(b"ping\n").await.unwrap();
        input.flush().await.unwrap();
    });
    assert_eq!(read(&mut output, 5), "ping\n");
    // Not a process of this machine's, for the memory report to read.
    assert_eq!(process.pid(), None);
}

#[test]
fn kill_ends_the_program_on_the_host() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let spec = spec("/bin/sh", &["-c", "echo $$; exec cat"]);
    // Its stdin held open: `cat` would end at its EOF.
    let ServerIo {
        input: _input,
        mut output,
        mut process,
        ..
    } = launcher(served(Hosts::local()))
        .launch(&spec, &root, &LaunchCancel::new())
        .unwrap();
    let mut pid = String::new();
    while !pid.ends_with('\n') {
        pid += &read(&mut output, 1);
    }

    process.kill();
    let exit = async_io::block_on(process.exited());
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    // Reaped there: the in-process host's programs are this process's.
    let alive = Command::new("/bin/sh")
        .args(["-c", &format!("kill -0 {} 2>/dev/null", pid.trim())])
        .status()
        .unwrap();
    assert!(!alive.success());
}

#[test]
fn a_bare_command_is_the_hosts_on_its_login_path() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let bin = root.join("login-bin");
    executable(&bin.join("here-ls"), "#!/bin/sh\nprintf '%s|' \"$PATH\"\n");
    let launcher = launcher(logged_in(&bin));

    let found = spec("here-ls", &[]);
    assert!(launcher.finds(&found, &root));
    let io = launcher
        .launch(&found, &root, &LaunchCancel::new())
        .unwrap();
    // It runs with the login PATH, as a local server does.
    let said = format!("{}|", bin.display());
    assert_eq!(output_and_exit(io, said.len()), (said, DONE));

    let missing = spec("gone-ls", &[]);
    assert!(!launcher.finds(&missing, &root));
    let Err(error) = launcher.launch(&missing, &root, &LaunchCancel::new()) else {
        panic!("a missing server launched");
    };
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
}

#[test]
fn a_bare_command_with_a_path_of_the_specs_own_is_looked_up_on_that() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let own = root.join("own-bin");
    executable(&own.join("own-ls"), "#!/bin/sh\nprintf own\n");
    // The login PATH has nothing.
    let launcher = launcher(logged_in(&root.join("login-bin")));
    let mut found = spec("own-ls", &[]);
    found.env = vec![("PATH".into(), own.display().to_string())];
    assert!(launcher.finds(&found, &root));
    let io = launcher
        .launch(&found, &root, &LaunchCancel::new())
        .unwrap();
    assert_eq!(output_and_exit(io, 3), ("own".into(), DONE));

    let mut missing = spec("gone-ls", &[]);
    missing.env = found.env.clone();
    assert!(!launcher.finds(&missing, &root));
}

#[test]
fn a_relative_command_is_under_the_root_on_the_host() {
    let _hung = watchdog();
    let (_dir, root) = root();
    executable(&root.join("tools/ls"), "#!/bin/sh\nprintf tools\n");
    let launcher = launcher(served(Hosts::local()));

    let found = spec("tools/ls", &[]);
    assert!(launcher.finds(&found, &root));
    let io = launcher
        .launch(&found, &root, &LaunchCancel::new())
        .unwrap();
    assert_eq!(output_and_exit(io, 5), ("tools".into(), DONE));
    assert!(!launcher.finds(&spec("tools/gone", &[]), &root));
    // A folder isn't a server.
    assert!(!launcher.finds(&spec("./tools", &[]), &root));
}

#[test]
fn a_cancelled_launch_starts_nothing() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let cancel = LaunchCancel::new();
    cancel.cancel();
    let spec = spec("/bin/sh", &["-c", "touch started"]);
    let Err(error) = launcher(served(Hosts::local())).launch(&spec, &root, &cancel) else {
        panic!("a cancelled launch started");
    };
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(!root.join("started").exists());
}

/// Which of a [`Held`] host's calls are held.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hold {
    Which,
    Spawn,
}

/// Where a [`Held`] host's call waits: reached, and let go.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<(bool, bool)>, Condvar)>);

impl Gate {
    fn wait_here(&self) {
        let (state, changed) = &*self.0;
        let mut state = state.lock().unwrap();
        state.0 = true;
        changed.notify_all();
        while !state.1 {
            state = changed.wait(state).unwrap();
        }
    }

    fn wait_reached(&self) {
        let (state, changed) = &*self.0;
        let mut state = state.lock().unwrap();
        while !state.0 {
            state = changed.wait(state).unwrap();
        }
    }

    fn let_go(&self) {
        let (state, changed) = &*self.0;
        state.lock().unwrap().1 = true;
        changed.notify_all();
    }
}

/// What a test sees of a [`Held`] host.
struct Watch {
    gate: Gate,
    /// A program's exit was dropped, which ends that program.
    exits: mpsc::Receiver<()>,
    /// How many programs it was asked to start.
    spawns: Arc<AtomicUsize>,
    /// Ends once every clone of the host has gone.
    gone: mpsc::Receiver<()>,
}

/// A remote host whose `which` or `spawn` waits, once reached, until it's
/// let go, and which says when the exit of a program it started is
/// dropped, which ends that program.
#[derive(Clone)]
struct Held {
    remote: RemoteHost,
    hold: Hold,
    gate: Gate,
    dropped: mpsc::Sender<()>,
    spawns: Arc<AtomicUsize>,
    _alive: mpsc::Sender<()>,
}

impl Held {
    fn new(remote: RemoteHost, hold: Hold) -> (Held, Watch) {
        let (dropped, exits) = mpsc::channel();
        let (alive, gone) = mpsc::channel();
        let held = Held {
            remote,
            hold,
            gate: Gate::default(),
            dropped,
            spawns: Arc::default(),
            _alive: alive,
        };
        let watch = Watch {
            gate: held.gate.clone(),
            exits,
            spawns: held.spawns.clone(),
            gone,
        };
        (held, watch)
    }

    fn wait_here(&self, hold: Hold) {
        if hold == self.hold {
            self.gate.wait_here();
        }
    }

    fn launcher(&self) -> RemoteLauncher {
        RemoteLauncher::new(Arc::new(self.clone()), Arc::new(self.remote.clone()))
    }
}

/// A program's exit that says when it's dropped.
struct Told {
    exit: Box<dyn ProcessExit>,
    dropped: mpsc::Sender<()>,
}

impl ProcessExit for Told {
    fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        self.exit.try_wait()
    }

    fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        self.exit.wait()
    }

    fn kill(&mut self) -> io::Result<std::process::ExitStatus> {
        self.exit.kill()
    }

    fn cancel_within(&mut self, grace: Duration) -> io::Result<std::process::ExitStatus> {
        self.exit.cancel_within(grace)
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        let _ = self.dropped.send(());
    }
}

impl ProcessHost for Held {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        self.spawns.fetch_add(1, Ordering::SeqCst);
        self.wait_here(Hold::Spawn);
        let mut io = self.remote.spawn(spec)?;
        io.exited = Box::new(Told {
            exit: io.exited,
            dropped: self.dropped.clone(),
        });
        Ok(io)
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        self.wait_here(Hold::Which);
        self.remote.which(program)
    }

    fn login_path(&self) -> Option<OsString> {
        self.remote.login_path()
    }
}

/// Launches `spec` with `launcher` on a thread, under `cancel`.
fn launching(
    launcher: RemoteLauncher,
    spec: ServerSpec,
    root: &Path,
    cancel: &LaunchCancel,
) -> thread::JoinHandle<io::Result<ServerIo>> {
    let (root, cancel) = (root.to_owned(), cancel.clone());
    thread::spawn(move || launcher.launch(&spec, &root, &cancel))
}

#[test]
fn a_launch_stopped_while_the_host_looks_its_command_up_returns_at_once() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let (held, watch) = Held::new(served(Hosts::local()), Hold::Which);
    let cancel = LaunchCancel::new();
    let launch = launching(held.launcher(), spec("sh", &[]), &root, &cancel);
    drop(held);
    watch.gate.wait_reached();

    cancel.cancel();
    let Err(error) = launch.join().unwrap() else {
        panic!("a stopped launch started");
    };
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    // The lookup answers now, and the launch's thread ends having started
    // nothing.
    watch.gate.let_go();
    assert!(watch.gone.recv().is_err());
    assert_eq!(watch.spawns.load(Ordering::SeqCst), 0);
}

#[test]
fn a_program_that_starts_after_its_launch_stopped_is_ended() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let (held, watch) = Held::new(served(Hosts::local()), Hold::Spawn);
    let cancel = LaunchCancel::new();
    let spec = spec("/bin/sh", &["-c", "exec cat"]);
    let launch = launching(held.launcher(), spec, &root, &cancel);
    watch.gate.wait_reached();

    cancel.cancel();
    let Err(error) = launch.join().unwrap() else {
        panic!("a stopped launch started");
    };
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    // It starts now, and its exit is dropped, which ends it on the host.
    watch.gate.let_go();
    watch.exits.recv().unwrap();
}

#[test]
fn finds_gives_up_on_a_host_that_doesnt_answer() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let (held, watch) = Held::new(served(Hosts::local()), Hold::Which);
    let launcher = held.launcher().finding_within(Duration::from_millis(50));
    assert!(!launcher.finds(&spec("sh", &[]), &root));
    watch.gate.let_go();
}

/// fe-lsp's fake server, which the host's program relays its stdio to: the
/// program writes what it reads to the FIFO `to-fake` and copies the FIFO
/// `from-fake` to its stdout, and threads here pass those bytes to the
/// fake and back.
fn relay_to(fake: &FakeServer, root: &Path) {
    for fifo in ["to-fake", "from-fake"] {
        let made = Command::new("mkfifo").arg(root.join(fifo)).status();
        assert!(made.unwrap().success());
    }
    let ServerIo {
        mut input,
        mut output,
        process,
        ..
    } = fake
        .launcher()
        .launch(&spec("fake", &[]), root, &LaunchCancel::new())
        .unwrap();
    let to_fake = root.join("to-fake");
    thread::spawn(move || {
        let _process = process;
        let mut from = std::fs::File::open(to_fake).unwrap();
        let mut buf = [0; 8192];
        loop {
            let n = from.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            let wrote = async_io::block_on(async {
                input.write_all(&buf[..n]).await?;
                input.flush().await
            });
            if wrote.is_err() {
                break;
            }
        }
    });
    let from_fake = root.join("from-fake");
    thread::spawn(move || {
        let mut to = std::fs::File::create(from_fake).unwrap();
        let mut buf = [0; 8192];
        loop {
            let n = async_io::block_on(output.read(&mut buf)).unwrap_or(0);
            if n == 0 || to.write_all(&buf[..n]).is_err() {
                break;
            }
        }
    });
}

#[test]
fn fe_lsps_fake_server_initializes_through_the_host() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let fake = FakeServer::new(Script::default());
    relay_to(&fake, &root);
    let (sender, events) = mpsc::channel();
    let mut manager = LspManager::new(Arc::new(launcher(served(Hosts::local()))), move |event| {
        sender.send(event).ok();
    });
    // Relative to the root, where the program runs.
    let spec = spec("/bin/sh", &["-c", "cat from-fake & exec cat > to-fake"]);
    let server = manager.start(spec, &root).unwrap();

    // `initialize` went through the program to the fake, its answer came
    // back, and `initialized` followed it.
    fake.wait_initialized();
    let status = |want: fn(&ServerStatus) -> bool| loop {
        match events.recv_timeout(WAIT).unwrap() {
            LspEvent::Status {
                server: of, status, ..
            } if of == server && want(&status) => return status,
            _ => {}
        }
    };
    status(|status| *status == ServerStatus::Ready);
    manager.stop(server);
    assert_eq!(
        status(|status| matches!(status, ServerStatus::Stopped(_))),
        ServerStatus::Stopped(None)
    );
}
