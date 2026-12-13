//! `RemoteHost`'s watch across a dropped link (D § 7, "On resume"): on the
//! resumed session it gets the paths that changed meanwhile, or the one
//! `Rescan` where they were too many, and only on a fresh session a `Rescan`
//! because nothing is known. A daemon in this process serves both links.

#![cfg(unix)]

use fe_host::{FsChange, Subscription, WatchHost};
use fe_remote_client::{Conn, Connection, RemoteHost};
use fe_remote_proto::{BUILD, Config as MuxConfig, Location, Mux, PathBytes, Resume, SessionToken};
use std::io;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;
use tenmoku_server::{Config, Daemon, Hosts, Paths};

/// How long a change may take to come: far past what a passing run needs.
const WAIT: Duration = Duration::from_secs(30);

/// A watch host the test feeds by hand.
#[derive(Default)]
struct FakeWatch(Mutex<Vec<SyncSender<Vec<FsChange>>>>);

impl WatchHost for FakeWatch {
    fn watch(&self, _root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
        let (tx, rx) = mpsc::sync_channel(0);
        self.0.lock().unwrap().push(tx);
        Ok(Subscription::new(rx, ()))
    }
}

impl FakeWatch {
    /// Hands `batch` to the server, and returns once it has been recorded.
    fn record(&self, batch: Vec<FsChange>) {
        let tx = self.0.lock().unwrap()[0].clone();
        tx.send(batch).unwrap();
        // Taken only once the batch before is dealt with.
        tx.send(Vec::new()).unwrap();
    }
}

struct Server {
    _dir: TempDir,
    daemon: Daemon,
    fake: Arc<FakeWatch>,
}

impl Server {
    fn new() -> Server {
        // In /tmp, so the daemon's socket path stays short.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let fake = Arc::new(FakeWatch::default());
        let watch = fake.clone();
        let config = Config {
            hosts: Arc::new(move || Hosts {
                watch: watch.clone(),
                ..Hosts::local()
            }),
            ..Config::default()
        };
        let paths = Paths::new(BUILD, Some(dir.path()), Some(dir.path())).unwrap();
        let daemon = Daemon::claim(paths, config).unwrap().unwrap();
        Server {
            _dir: dir,
            daemon,
            fake,
        }
    }

    /// A connection, resuming `session` if given, and the end to cut it by.
    fn connect(&self, session: Option<SessionToken>) -> (Connection, UnixStream) {
        let (client, server) = UnixStream::pair().unwrap();
        let server = tenmoku_server::socket_link(server).unwrap();
        let daemon = self.daemon.clone();
        thread::spawn(move || daemon.serve(server));
        let cut = client.try_clone().unwrap();
        let config = MuxConfig {
            heartbeat: None,
            ..MuxConfig::default()
        };
        let location = Location {
            destination: "test".into(),
            path: PathBytes(b"/".to_vec()),
        };
        let resume = session.map(|session| Resume {
            session,
            streams: Vec::new(),
        });
        let link = tenmoku_server::socket_link(client).unwrap();
        let (mux, welcome) = Mux::client(link, config, location, resume).unwrap();
        (Connection::over(mux, welcome), cut)
    }
}

/// A watch on a connection the test can cut.
struct Watching {
    server: Server,
    conn: Conn,
    cut: UnixStream,
    session: SessionToken,
    watch: Subscription<Vec<FsChange>>,
}

impl Watching {
    fn new() -> Watching {
        let server = Server::new();
        let (connection, cut) = server.connect(None);
        let session = connection.welcome().session;
        let conn = Conn::new(connection);
        let watch = RemoteHost::new(conn.clone())
            .watch(Path::new("/project"))
            .unwrap();
        Watching {
            server,
            conn,
            cut,
            session,
            watch,
        }
    }

    /// Cuts the link, and waits for both ends to know.
    fn cut(&self) {
        let link = self.conn.current().unwrap();
        self.cut.shutdown(Shutdown::Both).unwrap();
        link.mux().wait_lost();
        let session = self.session;
        let detached =
            |s: &tenmoku_server::Snapshot| s.session(session).is_some_and(|s| !s.attached);
        assert!(self.server.daemon.wait_for(detached));
    }

    fn resume(&mut self) {
        let (connection, cut) = self.server.connect(Some(self.session));
        self.cut = cut;
        assert!(self.conn.reconnected(connection), "the session is fresh");
    }

    /// The next `n` changes, however they're batched.
    fn changes(&self, n: usize) -> Vec<FsChange> {
        let mut got = Vec::new();
        while got.len() < n {
            got.extend(self.watch.recv_timeout(WAIT).expect("no change came"));
        }
        got
    }
}

fn path(name: &str) -> FsChange {
    FsChange::Path(PathBuf::from("/project").join(name))
}

#[test]
fn a_resumed_watch_gets_what_changed_while_the_link_was_down() {
    let mut w = Watching::new();
    w.server.fake.record(vec![path("seen")]);
    assert_eq!(w.changes(1), [path("seen")]);

    // Twice over: the watch counts what it has across links.
    for round in ["first", "second"] {
        let (a, b) = (path(&format!("{round}-a")), path(&format!("{round}-b")));
        w.cut();
        w.server.fake.record(vec![a.clone(), b.clone()]);
        w.resume();
        // Neither a Rescan nor what had arrived already.
        assert_eq!(w.changes(2), [a, b]);
    }
    assert_eq!(w.server.fake.0.lock().unwrap().len(), 1, "one watch");
}

#[test]
fn a_resumed_watch_whose_changes_overflowed_gets_the_one_rescan() {
    let mut w = Watching::new();
    w.cut();
    let many = (0..10_001).map(|i| path(&i.to_string())).collect();
    w.server.fake.record(many);
    w.resume();
    assert_eq!(w.changes(1), [FsChange::Rescan]);
    w.server.fake.record(vec![path("after")]);
    assert_eq!(w.changes(1), [path("after")]);
}

#[test]
fn a_watch_on_a_fresh_session_gets_a_rescan() {
    let w = Watching::new();
    w.cut();
    // A host that has never heard of the session.
    let other = Server::new();
    assert!(!w.conn.reconnected(other.connect(Some(w.session)).0));
    assert_eq!(w.changes(1), [FsChange::Rescan]);
    other.fake.record(vec![path("after")]);
    assert_eq!(w.changes(1), [path("after")]);
}
