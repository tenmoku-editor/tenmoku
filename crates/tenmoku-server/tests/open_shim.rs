//! The `tenmoku` command of a remote terminal (D § 6): first on the `PATH`
//! of each pty, it has the server ask the client, in a request the server
//! originates (D § 2.2), to open files.

#![cfg(unix)]

mod common;

use common::{BIN, Host, client_config};
use fe_remote_proto::{
    ControlOp, Event, Incoming, IoError, IoKind, Link, Mux, OPEN_FILES, OpenFile, OpenFiles,
    OpenTarget, Opened, PathBytes, PtyOpen, PtyOut, PtySize, SERVER_ORIGINATED, Status, Stream,
    WINDOW_ENV, chan,
};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use tempfile::TempDir;
use tenmoku_server::{Config, Paths, ShimConfig, serve, shim};

/// A session served in this process whose ptys get the command, and a
/// folder to run it in.
struct Session {
    client: Mux,
    served: JoinHandle<()>,
    /// Holds the shim's folder, which needs a short path.
    _tmp: TempDir,
    shims: PathBuf,
    cwd: PathBuf,
}

fn session() -> Session {
    let tmp = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let base = std::fs::canonicalize(tmp.path()).unwrap();
    let cwd = base.join("app");
    std::fs::create_dir(&cwd).unwrap();
    let shims = base.join("d");
    let config = Config {
        shim: Some(ShimConfig {
            exe: BIN.into(),
            dir: shims.clone(),
        }),
        ..Config::default()
    };
    let (client, server) = Link::pipe().unwrap();
    let served = thread::spawn(move || {
        serve(server, config).unwrap();
    });
    let (client, _) = common::handshake(client, client_config(), None).unwrap();
    Session {
        client,
        served,
        _tmp: tmp,
        shims,
        cwd,
    }
}

/// `sh -c script` on a pty of `client`'s, in `cwd`, as a terminal in window
/// 7 opens one.
fn sh(client: &Mux, script: &str, cwd: &Path, env: &[(&str, &str)]) -> Stream {
    let mut env: Vec<(String, String)> = (env.iter())
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    env.push((WINDOW_ENV.into(), "7".into()));
    let open = PtyOpen {
        shell: Some(("/bin/sh".into(), vec!["-c".into(), script.into()])),
        cwd: PathBytes::from(cwd),
        env,
        size: PtySize {
            rows: 24,
            cols: 80,
            cell_width: 8,
            cell_height: 16,
        },
        resumable: false,
    };
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Pty(open)))
        .unwrap();
    let Some(Event::Data(body)) = reply.recv() else {
        panic!("the pty didn't open");
    };
    let opened: Opened = reply.decode(&body).unwrap();
    // Dropping the request before its `End` cancels it, and the server then
    // hangs the shell up before it can send `Exited`.
    assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
    client.stream(opened.chan).unwrap()
}

/// Reads the pty to its end: its output and its exit code.
fn finish(mut pty: Stream) -> (String, Option<i32>) {
    let mut output = Vec::new();
    loop {
        match pty.recv() {
            Some(Event::Data(body)) => match pty.decode(&body).unwrap() {
                PtyOut::Started { .. } => {}
                PtyOut::Output(bytes) => output.extend(bytes),
                PtyOut::Exited(code) => return (String::from_utf8(output).unwrap(), code),
            },
            other => panic!("{other:?} before the exit"),
        }
    }
}

/// The next request to open files, which the server originates on the
/// control channel.
fn asked(client: &Mux) -> (OpenFiles, Incoming) {
    let incoming = client.accept().expect("a request");
    assert_eq!(incoming.header.chan, chan::CONTROL);
    assert_ne!(
        incoming.header.id & SERVER_ORIGINATED,
        0,
        "the server's id has the high bit"
    );
    match incoming.op::<ControlOp>().unwrap() {
        ControlOp::OpenFiles(open) => (open, incoming),
        other => panic!("{other:?}"),
    }
}

fn at(path: &Path, line: Option<u32>, column: Option<u32>) -> OpenFile {
    OpenFile {
        path: PathBytes::from(path),
        folder: false,
        line,
        column,
    }
}

#[test]
fn the_command_is_first_on_the_path_of_a_terminal() {
    let s = session();
    let pty = sh(&s.client, "echo \"$PATH\"; command -v tenmoku", &s.cwd, &[]);
    let (output, _) = finish(pty);
    let bin = s.shims.join("bin");
    let mut lines = output.lines();
    let path = lines.next().unwrap();
    assert_eq!(
        std::env::split_paths(path).next().as_deref(),
        Some(&*bin),
        "{output}"
    );
    assert!(
        std::env::split_paths(path).count() > 1,
        "the host's own follows"
    );
    assert_eq!(lines.next(), bin.join("tenmoku").to_str());
}

#[test]
fn a_path_the_client_set_follows_the_command() {
    let s = session();
    let set = [("PATH", "/opt/mine:/usr/bin:/bin")];
    let (output, _) = finish(sh(&s.client, "echo \"$PATH\"", &s.cwd, &set));
    assert_eq!(
        output.trim_end(),
        format!("{}:/opt/mine:/usr/bin:/bin", s.shims.join("bin").display())
    );
}

#[test]
fn it_asks_the_client_to_open_absolute_paths_at_their_positions() {
    let s = session();
    std::fs::create_dir(s.cwd.join("src")).unwrap();
    let pty = sh(
        &s.client,
        "cd src && tenmoku main.rs:3:4 ../new.rs:12 /etc/hosts 'a b.rs'",
        &s.cwd,
        &[],
    );
    let (open, incoming) = asked(&s.client);
    assert_eq!(
        open,
        OpenFiles {
            window: Some(7),
            files: vec![
                at(&s.cwd.join("src/main.rs"), Some(3), Some(4)),
                at(&s.cwd.join("new.rs"), Some(12), None),
                at(Path::new("/etc/hosts"), None, None),
                at(&s.cwd.join("src/a b.rs"), None, None),
            ],
            wait: false,
        }
    );
    incoming.stream.end(Status::Ok).unwrap();
    assert_eq!(finish(pty), (String::new(), Some(0)));
}

#[test]
fn a_folder_is_named_as_one() {
    let s = session();
    let pty = sh(&s.client, "tenmoku .", &s.cwd, &[]);
    let (open, incoming) = asked(&s.client);
    let folder = OpenFile {
        folder: true,
        ..at(&s.cwd, None, None)
    };
    assert_eq!(open.files, [folder]);
    incoming.stream.end(Status::Ok).unwrap();
    assert_eq!(finish(pty).1, Some(0));
}

#[test]
fn wait_returns_once_the_client_answers() {
    let s = session();
    let said = s.cwd.join("said");
    let script = format!("tenmoku --wait a.rs; echo done > {}", said.display());
    let pty = sh(&s.client, &script, &s.cwd, &[]);
    let (open, incoming) = asked(&s.client);
    assert!(open.wait);
    assert!(!said.exists(), "it waits");
    incoming.stream.end(Status::Ok).unwrap();
    assert_eq!(finish(pty).1, Some(0));
    assert!(said.exists());
}

#[test]
fn interrupting_a_wait_cancels_its_request() {
    let s = session();
    // Killed once the request is on its way.
    let go = s.cwd.join("go");
    let script = format!(
        "mkfifo {0}; tenmoku --wait a.rs & read _ < {0}; kill $!; wait $!; exit 3",
        go.display()
    );
    let pty = sh(&s.client, &script, &s.cwd, &[]);
    let (_, mut incoming) = asked(&s.client);
    std::fs::write(&go, "go\n").unwrap();
    // No uploads come on it: its end is the cancel.
    assert_eq!(incoming.stream.recv(), None);
    assert!(incoming.stream.cancelled());
    incoming.stream.end(Status::Cancelled).unwrap();
    assert_eq!(finish(pty).1, Some(3));
}

#[test]
fn a_refusal_is_printed_and_the_command_fails() {
    let s = session();
    let pty = sh(&s.client, "tenmoku a.rs", &s.cwd, &[]);
    let (_, incoming) = asked(&s.client);
    let refused = IoError {
        kind: IoKind::NotFound,
        message: "its window is closed".into(),
    };
    incoming.stream.end(Status::Error(refused)).unwrap();
    let (output, code) = finish(pty);
    assert_eq!(output.trim_end(), "tenmoku: its window is closed");
    assert_eq!(code, Some(1));
}

#[test]
fn more_files_than_one_request_opens_is_an_error_not_a_request() {
    let s = session();
    let script = format!("tenmoku $(seq 1 {})", OPEN_FILES + 1);
    let (output, code) = finish(sh(&s.client, &script, &s.cwd, &[]));
    assert!(output.contains("too many files"), "{output}");
    assert_eq!(code, Some(1));
}

#[test]
fn the_socket_goes_with_the_link() {
    let s = session();
    let script = format!("echo \"${}\"", shim::SOCKET_ENV);
    let (output, _) = finish(sh(&s.client, &script, &s.cwd, &[]));
    let socket = PathBuf::from(output.trim_end());
    assert_eq!(socket.parent(), Some(&*s.shims));
    assert!(common::exists(&socket));
    let mode = std::fs::metadata(&s.shims).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "the folder is this user's alone");

    drop(s.client);
    s.served.join().unwrap();
    assert!(!common::exists(&socket));
    let caller = shim::Caller {
        socket,
        window: None,
        cwd: s.cwd,
    };
    let refused = shim::open(&caller, Vec::new(), false).unwrap_err();
    assert!(refused.contains("isn't connected"), "{refused}");
}

/// Whether a terminal's socket fits `paths`: its name is six digits.
fn socket_fits(paths: &Paths) -> bool {
    paths.shim_dir().join("012def").as_os_str().len() < 104
}

#[test]
fn a_preview_build_in_a_34_byte_home_has_room_for_a_terminals_socket() {
    let home = format!("/home/{}", "m".repeat(28));
    let paths = Paths::new(PREVIEW, None, Some(Path::new(&home))).unwrap();
    assert!(paths.dir.starts_with(&home));
    assert!(socket_fits(&paths), "{paths:?}");
}

#[test]
fn a_folder_with_room_for_the_daemons_socket_alone_gives_way() {
    // The longest runtime dir the daemon's own socket fits.
    let room = 103 - "/tenmoku/".len() - PREVIEW.len() - ".sock".len();
    let run = format!("/{}", "r".repeat(room - 1));
    let paths = Paths::new(PREVIEW, Some(Path::new(&run)), None).unwrap();
    assert!(!paths.dir.starts_with(&run), "{paths:?}");
    assert!(socket_fits(&paths), "{paths:?}");

    // Short enough for both.
    let run = &run[..run.len() - 4];
    let paths = Paths::new(PREVIEW, Some(Path::new(run)), None).unwrap();
    assert!(paths.dir.starts_with(run), "{paths:?}");
    assert!(socket_fits(&paths), "{paths:?}");
}

const PREVIEW: &str = "0.3.1-preview.1+ab12cd34ef56";

/// Kills the daemon a test's `--stdio` started, whatever the outcome.
struct KillDaemon(Option<u32>);

impl Drop for KillDaemon {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // SAFETY: kill has no memory preconditions.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
    }
}

#[test]
fn a_daemon_gives_its_terminals_the_command_beside_its_socket() {
    let host = Host::new();
    let (client, _) = common::handshake(
        Link::spawn(&mut host.stdio()).unwrap(),
        client_config(),
        None,
    )
    .unwrap();
    let _kill = KillDaemon(host.paths().daemon_pid());
    let cwd = std::fs::canonicalize(&host.home).unwrap();
    let pty = sh(&client, "command -v tenmoku; tenmoku a.rs:2", &cwd, &[]);
    let (open, incoming) = asked(&client);
    assert_eq!(open.files, [at(&cwd.join("a.rs"), Some(2), None)]);
    incoming.stream.end(Status::Ok).unwrap();
    let (output, code) = finish(pty);
    assert_eq!(code, Some(0));
    let command = host.paths().shim_dir().join("bin/tenmoku");
    assert_eq!(output.trim_end(), command.to_str().unwrap());
}
