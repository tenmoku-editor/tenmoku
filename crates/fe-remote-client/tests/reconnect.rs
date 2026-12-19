//! A reconnect (D § 7): the [`Connector`] sends `Hello.resume`, its
//! connection says whether the session was resumed, a [`Conn`] says so to
//! the window and the stream owners, and a host whose server is missing or
//! another build is reinstalled on the way, as on any connect.

#![cfg(unix)]

mod common;

use common::{Host, States, no_prompts, probe, release, server_archive, uploading};
use fe_git::Askpass;
use fe_remote_client::testing::{plain_prelude, server_script};
use fe_remote_client::{
    Cancel, Conn, Connection, Connector, Link, Log, RemoteTransport, ServerSource, State,
};
use fe_remote_proto::{
    Accept, BUILD, Config as MuxConfig, Mux, Resume, SessionToken, StreamOffset, chan,
};
use std::ffi::OsStr;
use std::io::{self, Read as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tenmoku_server::clock::{Clock, ManualClock};
use tenmoku_server::{Daemon, Paths, socket_link};

/// A link's writer, which hangs up its direction as it drops, as a child's
/// stdin does.
struct Stdin(UnixStream);

impl io::Write for Stdin {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Drop for Stdin {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Write);
    }
}

/// What serves the far end of a link.
type Serve = Arc<dyn Fn(UnixStream) + Send + Sync>;

/// A host that has the server: the bootstrap's two lines, then `serve` on
/// the other end of a socket.
struct InProcess {
    serve: Serve,
    links: Mutex<Vec<(UnixStream, JoinHandle<()>)>>,
}

impl RemoteTransport for InProcess {
    fn spawn(&self, _argv: &[&OsStr], _askpass: &Askpass) -> io::Result<Link> {
        let (client, server) = UnixStream::pair()?;
        let cut = client.try_clone()?;
        let serve = self.serve.clone();
        let serving = thread::spawn(move || serve(server));
        self.links.lock().unwrap().push((cut, serving));
        let probe = probe(true);
        let lines = format!(
            "TENMOKU-BOOT 1 {} {} present\nTENMOKU-BOOT ready\n",
            probe.os, probe.arch
        );
        Ok(Link {
            reader: Box::new(io::Cursor::new(lines).chain(client.try_clone()?)),
            writer: Box::new(Stdin(client)),
            child: Command::new("true").stdin(Stdio::null()).spawn()?,
            keep: None,
            cut: None,
        })
    }

    fn describe(&self) -> String {
        "in process".into()
    }
}

impl InProcess {
    fn new(serve: impl Fn(UnixStream) + Send + Sync + 'static) -> Arc<InProcess> {
        Arc::new(InProcess {
            serve: Arc::new(serve),
            links: Mutex::default(),
        })
    }

    /// Cuts the last link, and waits until its server has seen it go.
    fn drop_link(&self) {
        let (link, serving) = self.links.lock().unwrap().pop().unwrap();
        // It may be hung up already.
        let _ = link.shutdown(Shutdown::Both);
        // A daemon that misses the cut fails the test in seconds, not at
        // the runner's timeout.
        let deadline = Instant::now() + Duration::from_secs(20);
        while !serving.is_finished() {
            assert!(
                Instant::now() < deadline,
                "the daemon's serve_link did not see its link cut within 20 s"
            );
            thread::sleep(Duration::from_millis(5));
        }
        serving.join().unwrap();
    }
}

fn connector(transport: Arc<InProcess>) -> Connector {
    Connector {
        transport,
        host: "test".into(),
        location: fe_remote_proto::testing::location(),
        // The host has the server, so nothing asks for an archive.
        source: release(Vec::new()),
        mux: MuxConfig {
            heartbeat: None,
            ..MuxConfig::default()
        },
        sign_in: fe_remote_client::testing::sign_in(
            &common::fixture(),
            std::env::temp_dir(),
            no_prompts(),
        ),
    }
}

fn connect(connector: &Connector, resume: Option<Resume>) -> Connection {
    connector
        .connect_resuming(resume, &Cancel::new(), Log::default(), |_| {})
        .unwrap()
}

fn resume_of(session: SessionToken) -> Option<Resume> {
    Some(Resume {
        session,
        streams: Vec::new(),
    })
}

/// A tenmoku-server daemon in this process, on a manual clock.
struct Server {
    _dir: TempDir,
    clock: ManualClock,
    transport: Arc<InProcess>,
}

const GRACE: Duration = Duration::from_secs(600);

impl Server {
    fn new() -> Server {
        // Short, for the socket's path.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let paths = Paths::new(BUILD, Some(dir.path()), Some(dir.path())).unwrap();
        let clock = ManualClock::new();
        let config = tenmoku_server::Config {
            clock: Clock::Manual(clock.clone()),
            grace: GRACE,
            ..tenmoku_server::Config::default()
        };
        let daemon = Daemon::claim(paths, config).unwrap().unwrap();
        let transport = InProcess::new(move |stream| {
            daemon.serve(socket_link(stream).unwrap()).unwrap();
        });
        Server {
            _dir: dir,
            clock,
            transport,
        }
    }
}

#[test]
fn a_reconnect_with_the_token_resumes_the_session() {
    let server = Server::new();
    let connector = connector(server.transport.clone());
    let first = connect(&connector, None);
    assert!(!first.resumed());
    let token = first.welcome().session;
    let conn = Conn::new(first);

    server.transport.drop_link();
    let again = connect(&connector, resume_of(token));
    assert!(again.resumed());
    assert_eq!(again.welcome().session, token);
    assert!(again.log().contains("resumed the session"));
    assert!(conn.reconnected(again));
    assert_eq!(conn.fresh_sessions(), 0);
}

#[test]
fn a_stale_token_gets_a_fresh_session() {
    let server = Server::new();
    let connector = connector(server.transport.clone());
    let first = connect(&connector, None);
    let token = first.welcome().session;
    let conn = Conn::new(first);

    // Its grace is over.
    server.transport.drop_link();
    server.clock.advance(GRACE);
    let late = connect(&connector, resume_of(token));
    assert!(!late.resumed());
    assert_ne!(late.welcome().session, token);
    assert!(late.log().contains("started a fresh one"));
    let fresh = late.welcome().session;
    assert!(!conn.reconnected(late));
    assert_eq!(conn.fresh_sessions(), 1);

    // A token the server never gave.
    server.transport.drop_link();
    let unknown = connect(&connector, resume_of(SessionToken([9; 16])));
    assert!(!unknown.resumed());
    assert!(!conn.reconnected(unknown));
    assert_eq!(conn.fresh_sessions(), 2);

    // The count stays past a resume, for who looks late.
    let current = conn.current().unwrap().welcome().session;
    assert_ne!(current, fresh);
    server.transport.drop_link();
    conn.disconnected();
    let back = connect(&connector, resume_of(current));
    assert!(back.resumed());
    assert!(conn.reconnected(back));
    assert_eq!(conn.fresh_sessions(), 2);
}

#[test]
fn the_resume_goes_in_the_hello() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let transport = InProcess::new({
        let seen = seen.clone();
        move |stream| {
            let config = MuxConfig {
                heartbeat: None,
                ..MuxConfig::default()
            };
            let link = socket_link(stream).unwrap();
            let (mux, _) = Mux::server(link, config, |hello| {
                seen.lock().unwrap().push(hello.resume.clone());
                Ok(Accept {
                    session: SessionToken([1; 16]),
                    streams: Vec::new(),
                })
            })
            .unwrap();
            mux.wait_lost();
        }
    });
    let connector = connector(transport.clone());
    let resume = Resume {
        session: SessionToken([1; 16]),
        streams: vec![
            StreamOffset {
                chan: chan::FIRST_DYNAMIC,
                recv_next: 4096,
            },
            StreamOffset {
                chan: chan::FIRST_DYNAMIC + 1,
                recv_next: 0,
            },
        ],
    };
    connect(&connector, None).close();
    transport.drop_link();
    let again = connect(&connector, Some(resume.clone()));
    assert!(again.resumed());
    again.close();
    transport.drop_link();
    assert_eq!(*seen.lock().unwrap(), [None, Some(resume)]);
}

/// A reconnect's states over a host running the bootstrap, whose installed
/// server is `installed`.
fn reconnect_states(installed: Option<&str>) -> (Vec<State>, Vec<State>) {
    let host = Host::new();
    if let Some(build) = installed {
        host.install(BUILD, &server_script(&common::fixture(), build, &[]));
    }
    let archive = server_archive(BUILD, &[], 200 * 1024);
    let upload = uploading(archive.len() as u64);
    let source: ServerSource = release(archive);
    let connector = host.connector(host.transport(plain_prelude()), source, no_prompts());
    let states = States::default();
    let connection = connector
        .connect_resuming(
            resume_of(SessionToken([9; 16])),
            &Cancel::new(),
            Log::default(),
            states.recorder(),
        )
        .unwrap();
    assert_eq!(connection.welcome().build, BUILD);
    assert!(!connection.resumed());
    connection.close();
    (states.take(), upload)
}

#[test]
fn a_reconnect_installs_a_missing_server_before_the_handshake() {
    let (states, upload) = reconnect_states(None);
    let mut expected = vec![State::Connecting, State::Probing(probe(false))];
    expected.extend(upload);
    expected.extend([State::Starting, State::Connected]);
    assert_eq!(states, expected);
}

#[test]
fn a_reconnect_reinstalls_another_builds_server() {
    let (states, upload) = reconnect_states(Some("9.9.9+other"));
    let mut expected = vec![
        State::Connecting,
        State::Probing(probe(true)),
        State::Starting,
        State::Reinstalling {
            theirs: "9.9.9+other".into(),
        },
        State::Connecting,
        State::Probing(probe(true)),
    ];
    expected.extend(upload);
    expected.extend([State::Starting, State::Connected]);
    assert_eq!(states, expected);
}
