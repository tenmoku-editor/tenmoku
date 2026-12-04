//! Cancelling a connect (T2055 review F3): its [`Cancel`] kills and reaps
//! the child, withdraws a sign-in prompt waiting, and stops the server's
//! download or upload, and the connect fails at once with
//! [`ConnectError::Cancelled`], its log ending `cancelled`. Over the child
//! transport, whose "ssh" writes its pid for the test to look for after.

#![cfg(unix)]

mod common;

use common::{Host, States, no_prompts, release, server_archive};
use fe_net::Client;
use fe_remote_client::{
    Answer, Cancel, ConnectError, Connection, Connector, Download, Failed, ServerSource, State,
};
use fe_remote_proto::BUILD;
use kiln_command::{Capability, Grants};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// The release's signing key, to make a key the download accepts.
#[allow(dead_code)]
#[path = "../../fastedit/src/update_signature.rs"]
mod update_signature;

/// How long a cancelled connect may take to end, under a loaded gate.
const PROMPTLY: Duration = Duration::from_secs(10);

/// A prelude that writes its pid to `pid`, then runs `then`, a shell
/// command, with the bootstrap's argv as `"$@"`.
fn prelude(pid: &Path, then: &str) -> Vec<OsString> {
    let script = format!("echo $$ > '{}'; {then}", pid.display());
    ["sh", "-c", &script, "sh"].map(OsString::from).to_vec()
}

/// The pid the prelude wrote, once it has.
fn pid_in(path: &Path) -> u32 {
    let deadline = Instant::now() + PROMPTLY;
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if let Ok(pid) = text.trim().parse() {
            return pid;
        }
        assert!(Instant::now() < deadline, "the child never started");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether `pid` is gone, reaped: `ps` lists a zombie still.
fn gone(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().is_empty()
}

/// `connector`'s connect until `cancel`, on a thread of its own.
fn connecting(
    connector: Connector,
    cancel: &Cancel,
    states: &States,
) -> mpsc::Receiver<Result<Connection, Failed>> {
    let (done, ended) = mpsc::channel();
    let (cancel, on_state) = (cancel.clone(), states.recorder());
    std::thread::spawn(move || {
        let _ = done.send(connector.connect_until(&cancel, on_state));
    });
    ended
}

/// How a cancelled connect failed, once it has, soon after.
fn cancelled(ended: &mpsc::Receiver<Result<Connection, Failed>>) -> Failed {
    match ended.recv_timeout(PROMPTLY) {
        Ok(Err(failed)) => {
            assert!(
                matches!(failed.error, ConnectError::Cancelled { .. }),
                "{:?}",
                failed.error
            );
            assert_eq!(failed.error.to_string(), "Cancelled the connect to test.");
            failed
        }
        Ok(Ok(_)) => panic!("it connected"),
        Err(_) => panic!("still connecting {PROMPTLY:?} after the cancel"),
    }
}

/// The log's lines.
fn lines(log: &str) -> Vec<&str> {
    log.lines().collect()
}

#[test]
fn cancelling_while_ssh_runs_kills_and_reaps_it() {
    let host = Host::new();
    let pid = host.dir.path().join("pid");
    // An ssh that never gets through.
    let connector = host.connector(
        host.transport(prelude(&pid, "exec sleep 600")),
        release(server_archive(BUILD, &[], 0)),
        no_prompts(),
    );
    let (cancel, states) = (Cancel::new(), States::default());
    let ended = connecting(connector, &cancel, &states);
    let pid = pid_in(&pid);

    cancel.cancel();
    let failed = cancelled(&ended);
    assert!(gone(pid), "the child {pid} is still there");
    assert_eq!(states.take(), [State::Connecting]);
    // What was logged, then the cancel.
    let log = lines(&failed.log);
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[0].starts_with("bootstrap: child test (installing to "));
    assert_eq!(log[1], "cancelled");
}

/// A connect over `then` (the prelude's command), cancelled once it's
/// had time to reach its wait on the child, which is still running: it
/// fails at once, the child killed and reaped.
fn cancelled_while_the_child_lingers(then: &str) -> Failed {
    let host = Host::new();
    let pid = host.dir.path().join("pid");
    let connector = host.connector(
        host.transport(prelude(&pid, then)),
        release(server_archive(BUILD, &[], 0)),
        no_prompts(),
    );
    let (cancel, states) = (Cancel::new(), States::default());
    let ended = connecting(connector, &cancel, &states);
    let pid = pid_in(&pid);
    // Its output's over: the connect waits for it to exit, which it won't.
    std::thread::sleep(Duration::from_millis(300));
    assert!(ended.try_recv().is_err(), "the connect waits on the child");

    cancel.cancel();
    let failed = cancelled(&ended);
    assert!(gone(pid), "the child {pid} is still there");
    assert_eq!(lines(&failed.log).last(), Some(&"cancelled"));
    failed
}

#[test]
fn cancelling_once_the_output_has_ended_kills_the_child_still_running() {
    // An ssh that closes its stdout and stays.
    cancelled_while_the_child_lingers("exec >&-; exec sleep 600");
}

#[test]
fn cancelling_after_an_install_error_kills_the_child_still_running() {
    // The host is this one, with the server present: no upload, then an
    // error, and the "ssh" stays.
    let said = "printf 'TENMOKU-BOOT 1 %s %s present\\nTENMOKU-BOOT error no space left\\n' \
                \"$(uname -s)\" \"$(uname -m)\"; exec sleep 600";
    let failed = cancelled_while_the_child_lingers(said);
    let log = lines(&failed.log);
    assert!(
        log.contains(&"bootstrap: TENMOKU-BOOT error no space left"),
        "{log:?}"
    );
}

/// A connect to a host with the server, cancelled as it reaches `state`.
fn cancelled_at(state: State) {
    let host = Host::new();
    let pid = host.dir.path().join("pid");
    let server = fe_remote_client::testing::server_script(&common::fixture(), BUILD, &[]);
    host.install(BUILD, &server);
    let connector = host.connector(
        host.transport(prelude(&pid, "exec \"$@\"")),
        release(Vec::new()),
        no_prompts(),
    );
    let (cancel, states) = (Cancel::new(), States::default());
    let (done, ended) = mpsc::channel();
    let on_state = {
        let (cancel, record, state) = (cancel.clone(), states.recorder(), state.clone());
        move |reached: &State| {
            record(reached);
            if *reached == state {
                cancel.cancel();
            }
        }
    };
    let connecting = cancel.clone();
    std::thread::spawn(move || {
        let _ = done.send(connector.connect_until(&connecting, on_state));
    });
    let failed = cancelled(&ended);
    let pid = pid_in(&pid);
    assert!(gone(pid), "the server {pid} is still there");
    assert!(states.take().contains(&state));
    assert_eq!(lines(&failed.log).last(), Some(&"cancelled"));
}

#[test]
fn cancelling_as_the_handshake_starts_ends_the_server() {
    cancelled_at(State::Starting);
}

#[test]
fn cancelling_as_the_connection_is_made_closes_it() {
    cancelled_at(State::Connected);
}

#[test]
fn cancelling_a_sign_in_withdraws_its_prompt() {
    let host = Host::new();
    let pid = host.dir.path().join("pid");
    let (asked, prompted) = mpsc::channel();
    let withdrawn = Arc::new(Mutex::new(None));
    let seen = withdrawn.clone();
    // Waits for the user, who never answers.
    let answer: Answer = Arc::new(move |request, withdrawn| {
        let _ = asked.send(request.prompt.clone());
        let deadline = Instant::now() + PROMPTLY;
        while !withdrawn.is_withdrawn() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        *seen.lock().unwrap() = Some(withdrawn.is_withdrawn());
        None
    });
    let asking = "\"$SSH_ASKPASS\" 'Password:' >/dev/null && exec \"$@\"";
    let connector = host.connector(
        host.transport(prelude(&pid, asking)),
        release(server_archive(BUILD, &[], 0)),
        answer,
    );
    let (cancel, states) = (Cancel::new(), States::default());
    let ended = connecting(connector, &cancel, &states);
    let pid = pid_in(&pid);
    let prompt = prompted.recv_timeout(PROMPTLY).expect("a prompt");
    assert_eq!(prompt, "Password:");

    cancel.cancel();
    let failed = cancelled(&ended);
    assert!(gone(pid), "the child {pid} is still there");
    let deadline = Instant::now() + PROMPTLY;
    while withdrawn.lock().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        *withdrawn.lock().unwrap(),
        Some(true),
        "the prompt's withdrawn"
    );
    assert_eq!(
        states.take(),
        [
            State::Connecting,
            State::SigningIn {
                prompt: "Password:".into()
            }
        ]
    );
    assert_eq!(lines(&failed.log).last(), Some(&"cancelled"));
}

#[test]
fn cancelling_the_upload_stops_it() {
    let host = Host::new();
    let pid = host.dir.path().join("pid");
    let cancel = Cancel::new();
    // Many chunks; cancelled once the first has gone.
    let archive = server_archive(BUILD, &[], 1 << 20);
    let connector = host.connector(
        host.transport(prelude(&pid, "exec \"$@\"")),
        release(archive),
        no_prompts(),
    );
    let states = States::default();
    let (done, ended) = mpsc::channel();
    let on_state = {
        let (cancel, record) = (cancel.clone(), states.recorder());
        move |state: &State| {
            record(state);
            if matches!(state, State::Uploading { sent, .. } if *sent > 0) {
                cancel.cancel();
            }
        }
    };
    let connecting = cancel.clone();
    std::thread::spawn(move || {
        let _ = done.send(connector.connect_until(&connecting, on_state));
    });
    let failed = cancelled(&ended);
    let pid = pid_in(&pid);
    assert!(gone(pid), "the child {pid} is still there");

    let states = states.take();
    let uploads: Vec<_> = (states.iter())
        .filter_map(|state| match state {
            State::Uploading { sent, total } => Some((*sent, *total)),
            _ => None,
        })
        .collect();
    let total = uploads[0].1;
    assert_eq!(uploads, [(0, total), (64 * 1024, total)], "no more after");
    assert!(!matches!(
        states.last(),
        Some(State::Starting | State::Connected)
    ));
    assert!(!host.server(BUILD).exists(), "nothing installed");
    // What was logged up to the cancel, then the cancel: nothing the
    // bootstrap says of the cut-short archive.
    let log = lines(&failed.log);
    let sending = log
        .iter()
        .position(|line| line.starts_with("bootstrap: sending "));
    assert_eq!(sending, Some(log.len() - 2), "{log:?}");
    assert_eq!(log.last(), Some(&"cancelled"));
}

/// A release server whose archive's download never ends: it sends the
/// head and a few bytes, then waits for the client to hang up.
struct Stalling {
    addr: SocketAddr,
    /// Hears when the archive's asked for, and when its request has gone.
    archive: mpsc::Receiver<&'static str>,
}

impl Stalling {
    fn start() -> Stalling {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (told, archive) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let path = request_path(&mut stream);
                if !path.ends_with(".tar.gz") {
                    // The sums and their signature: checked only after the
                    // archive, which never comes.
                    let body = b"unchecked";
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                    continue;
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Length: 10000000\r\n\r\n";
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&[0; 1024]);
                let _ = told.send("asked");
                // Ends once the client has dropped the connection.
                let _ = stream.read_to_end(&mut Vec::new());
                let _ = told.send("gone");
            }
        });
        Stalling { addr, archive }
    }

    fn url(&self) -> String {
        format!("http://{}/releases/download", self.addr)
    }
}

/// The request line's path, once the whole head has been read.
fn request_path(stream: &mut std::net::TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    head.split(' ').nth(1).unwrap_or_default().to_owned()
}

/// Every file under `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => found.extend(files(&path)),
            false => found.push(path),
        }
    }
    found
}

#[test]
fn cancelling_the_download_drops_it_and_caches_nothing() {
    let host = Host::new();
    let pid = host.dir.path().join("pid");
    let server = Stalling::start();
    let cache = tempfile::tempdir().unwrap();
    let grants: Grants = [Capability::parse("net:127.0.0.1").unwrap()]
        .into_iter()
        .collect();
    let (public, _) = update_signature::generate();
    let download = Download {
        client: Client::new(&grants).with_idle_timeout(Duration::from_secs(60)),
        releases: server.url(),
        build: "0.3.0+ab12cd3".into(),
        cache: cache.path().to_owned(),
        public_key: Some(public),
    };
    let cancel = Cancel::new();
    let connector = host.connector(
        host.transport(prelude(&pid, "exec \"$@\"")),
        ServerSource::Release(download.release_until(cancel.clone(), |_, _| {})),
        no_prompts(),
    );
    let ended = connecting(connector, &cancel, &States::default());
    let asked = server.archive.recv_timeout(PROMPTLY);
    assert_eq!(asked, Ok("asked"), "the archive's download started");

    cancel.cancel();
    cancelled(&ended);
    let dropped = server.archive.recv_timeout(PROMPTLY);
    assert_eq!(dropped, Ok("gone"), "the download's connection closed");
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new(), "nothing cached");
    let pid = pid_in(&pid);
    assert!(gone(pid), "the child {pid} is still there");
}

#[test]
fn a_cancelled_download_alone_fails_as_cancelled() {
    let server = Stalling::start();
    let cache = tempfile::tempdir().unwrap();
    let grants: Grants = [Capability::parse("net:127.0.0.1").unwrap()]
        .into_iter()
        .collect();
    let (public, _) = update_signature::generate();
    let download = Download {
        client: Client::new(&grants).with_idle_timeout(Duration::from_secs(60)),
        releases: server.url(),
        build: "0.3.0+ab12cd3".into(),
        cache: cache.path().to_owned(),
        public_key: Some(public),
    };
    let cancel = Cancel::new();
    let (done, ended) = mpsc::channel();
    let cancelling = cancel.clone();
    std::thread::spawn(move || {
        let asset = fe_remote_client::Asset::LinuxX86_64;
        let _ = done.send(download.archive_until(asset, &cancelling, &|_| {}));
    });
    assert_eq!(server.archive.recv_timeout(PROMPTLY), Ok("asked"));

    cancel.cancel();
    let error = ended.recv_timeout(PROMPTLY).expect("it ends").unwrap_err();
    assert_eq!(
        error.to_string(),
        "Cancelled the download of tenmoku-server 0.3.0."
    );
    assert_eq!(server.archive.recv_timeout(PROMPTLY), Ok("gone"));
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new(), "nothing cached");
}

#[test]
fn a_cancel_is_shared_by_its_clones_and_stays() {
    let cancel = Cancel::new();
    let before = cancel.cancelled();
    let clone = cancel.clone();
    assert!(!cancel.is_cancelled());
    clone.cancel();
    clone.cancel();
    assert!(cancel.is_cancelled());
    // Waiting before it was cancelled, or after.
    futures::executor::block_on(before);
    futures::executor::block_on(cancel.cancelled());
}
