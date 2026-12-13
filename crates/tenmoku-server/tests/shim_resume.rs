//! A kept pty's `tenmoku` command (D § 6) follows its session, not its link:
//! the pty's environment is fixed at spawn, so the socket it names outlives
//! a dropped link, and a request goes to the session's next link. Past the
//! grace the socket is gone, and the command fails at once.

#![cfg(unix)]

mod common;

use common::{BIN, Host, run_daemon, serve_client, wait_within};
use fe_remote_proto::{
    ControlOp, Event, Mux, OpenTarget, Opened, PathBytes, PtyOpen, PtyOut, PtySize, Resume,
    SessionToken, Status, StreamEvent, WINDOW_ENV, chan,
};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tenmoku_server::{Config, Daemon, Hosts, ShimConfig, TERM_WAIT};

const WAIT_LIMIT: Duration = Duration::from_secs(30);
const CLIENT_CAP: usize = 64 * 1024;

/// A folder with a short path, which the shim's socket needs.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn config(shims: &Path, grace: Duration) -> Config {
    Config {
        grace,
        shim: Some(ShimConfig {
            exe: BIN.into(),
            dir: shims.to_path_buf(),
        }),
        ..Config::default()
    }
}

/// Opens a resumable pty running `script` in `cwd` and waits for its shell
/// to start. The stream is kept for the resume.
fn open(client: &Mux, script: &str, cwd: &Path) -> fe_remote_proto::ResumableStream {
    let open = PtyOpen {
        shell: Some(("/bin/sh".into(), vec!["-c".into(), script.into()])),
        cwd: PathBytes(cwd.as_os_str().as_bytes().to_vec()),
        env: vec![(WINDOW_ENV.into(), "7".into())],
        size: PtySize {
            rows: 24,
            cols: 80,
            cell_width: 8,
            cell_height: 16,
        },
        resumable: true,
    };
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Pty(open)))
        .unwrap();
    let Some(Event::Data(body)) = reply.recv() else {
        panic!("the pty didn't open");
    };
    let opened: Opened = reply.decode(&body).unwrap();
    assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
    let mut stream = client.resumable(opened.chan, CLIENT_CAP).unwrap();
    let started = stream.recv();
    let Some(StreamEvent::Data(body)) = started else {
        panic!("no start: {started:?}");
    };
    assert!(matches!(
        stream.decode::<PtyOut>(&body).unwrap(),
        PtyOut::Started { .. }
    ));
    stream
}

/// A shell that waits for `go`, runs `tenmoku a.rs`, and records its exit
/// code and what it said. It ignores TERM, to outlast its session's end.
fn script(dir: &Path) -> String {
    let d = dir.display();
    format!(
        "trap '' TERM; : > {d}/ready; until [ -e {d}/go ]; do sleep 0.05; done; \
         tenmoku a.rs 2> {d}/err; echo $? > {d}/rc; sleep 5"
    )
}

/// Cuts `client`'s link and waits for `token` to be detached.
fn drop_link(daemon: &Daemon, client: Mux, token: SessionToken) {
    client.close();
    assert!(
        wait_within(daemon, WAIT_LIMIT, |s| s
            .session(token)
            .is_some_and(|s| !s.attached)),
        "{:?}",
        daemon.snapshot()
    );
}

/// Waits for the shell to have installed its trap: a start says only that
/// the process exists.
fn wait_for_path(path: &Path) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !path.exists() {
        assert!(Instant::now() < deadline, "{} never came", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_file(path: &Path) -> String {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(Instant::now() < deadline, "{} never came", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_kept_ptys_command_opens_on_the_new_link() {
    let host = Host::new();
    let (_tmp, base) = folder();
    let grace = Duration::from_secs(60);
    let running = run_daemon(&host, config(&base.join("d"), grace));
    let daemon = &running.daemon;
    let (client, welcome, _served) = serve_client(daemon, None);
    let token = welcome.session;
    let stream = open(&client, &script(&base), &base);
    wait_for_path(&base.join("ready"));
    drop_link(daemon, client, token);

    let resume = Resume {
        session: token,
        streams: vec![stream.handle().offset()],
    };
    let (client, welcome, _served) = serve_client(daemon, Some(resume));
    assert_eq!(welcome.session, token);
    let answer = welcome.streams[0];
    client.resume(&stream.handle(), answer).unwrap();

    std::fs::write(base.join("go"), "").unwrap();
    let incoming = client.accept().expect("the open request");
    let ControlOp::OpenFiles(open) = incoming.op::<ControlOp>().unwrap() else {
        panic!("not an open request");
    };
    assert_eq!(open.window, Some(7));
    assert_eq!(open.files[0].path.to_path_buf(), base.join("a.rs"));
    incoming.stream.end(Status::Ok).unwrap();
    assert_eq!(wait_for_file(&base.join("rc")), "0\n");
}

#[test]
fn a_kept_ptys_command_fails_once_the_grace_has_ended() {
    let host = Host::new();
    let (_tmp, base) = folder();
    let grace = Duration::from_secs(60);
    let running = run_daemon(&host, config(&base.join("d"), grace));
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (client, welcome, _served) = serve_client(daemon, None);
    let token = welcome.session;
    let _stream = open(&client, &script(&base), &base);
    wait_for_path(&base.join("ready"));
    drop_link(daemon, client, token);

    clock.advance(grace);
    assert!(daemon.settle());
    // The shell ignores its TERM, and is still there until the KILL.
    std::fs::write(base.join("go"), "").unwrap();
    assert_eq!(wait_for_file(&base.join("rc")), "1\n");
    assert!(
        !std::fs::read_to_string(base.join("err"))
            .unwrap_or_default()
            .is_empty(),
        "it says why"
    );
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
}

#[test]
fn a_command_run_as_the_resume_is_served_reaches_the_new_link() {
    let host = Host::new();
    let (_tmp, base) = folder();
    let grace = Duration::from_secs(60);
    // The second session setup, the resumed link's, holds at its hosts until
    // the test lets it go: the pty has resumed by then, and its shell
    // runs the command.
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let made = AtomicUsize::new(0);
    let config = Config {
        hosts: Arc::new(move || {
            if made.fetch_add(1, Ordering::SeqCst) == 1 {
                let _ = held.lock().unwrap().recv_timeout(WAIT_LIMIT);
            }
            Hosts::local()
        }),
        ..config(&base.join("d"), grace)
    };
    let running = run_daemon(&host, config);
    let daemon = &running.daemon;
    let (client, welcome, _served) = serve_client(daemon, None);
    let token = welcome.session;
    let stream = open(&client, &script(&base), &base);
    wait_for_path(&base.join("ready"));
    drop_link(daemon, client, token);

    let resume = Resume {
        session: token,
        streams: vec![stream.handle().offset()],
    };
    let (client, welcome, _served) = serve_client(daemon, Some(resume));
    client.resume(&stream.handle(), welcome.streams[0]).unwrap();
    std::fs::write(base.join("go"), "").unwrap();
    let incoming = client.accept().expect("the open request");
    assert!(matches!(
        incoming.op::<ControlOp>().unwrap(),
        ControlOp::OpenFiles(_)
    ));
    release.send(()).unwrap();
    incoming.stream.end(Status::Ok).unwrap();
    assert_eq!(wait_for_file(&base.join("rc")), "0\n");
}
