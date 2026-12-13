//! What the resume tests share: a tenmoku-server daemon in this process, a
//! client of it that can lose its link and reconnect, and what they give the
//! programs they run.

use super::Host;
use fe_remote_client::{Conn, Connection, RemoteHost};
use fe_remote_proto::testing::location;
use fe_remote_proto::{BUILD, Config as MuxConfig, Link, Mux, Resume};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::{self, JoinHandle};
use tempfile::TempDir;
use tenmoku_server::{Daemon, Paths};

/// A daemon in this process, and a folder on it.
pub struct Server {
    daemon: Daemon,
    _host: Host,
    _dir: TempDir,
    pub cwd: PathBuf,
}

impl Server {
    pub fn new() -> Server {
        let host = Host::new();
        let runtime = host.dir.path();
        let paths = Paths::new(BUILD, Some(runtime), Some(runtime)).unwrap();
        let daemon = Daemon::claim(paths, tenmoku_server::Config::default())
            .unwrap()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cwd = std::fs::canonicalize(dir.path()).unwrap();
        Server {
            daemon,
            _host: host,
            _dir: dir,
            cwd,
        }
    }

    /// A connection that resumes `resume` over `link`'s ends, and the
    /// thread serving it.
    pub fn connect(
        &self,
        (ours, theirs): (Link, Link),
        resume: Option<Resume>,
    ) -> (Connection, JoinHandle<()>) {
        let daemon = self.daemon.clone();
        let served = thread::spawn(move || {
            // A cut link ends it, one way or another.
            let _ = daemon.serve(theirs);
        });
        let config = MuxConfig {
            heartbeat: None,
            ..MuxConfig::default()
        };
        let (mux, welcome) = Mux::client(ours, config, location(), resume).unwrap();
        (Connection::over(mux, welcome), served)
    }

    pub fn client(&self, link: (Link, Link)) -> (Client, JoinHandle<()>) {
        let (connection, served) = self.connect(link, None);
        let conn = Conn::new(connection);
        let remote = RemoteHost::new(conn.clone());
        (Client { conn, remote }, served)
    }

    /// Reconnects `client` once both ends have seen the old link go,
    /// listing what its host says to.
    pub fn reconnect(&self, client: &Client, old: JoinHandle<()>) -> JoinHandle<()> {
        old.join().unwrap();
        client.until_lost();
        let resume = Resume {
            session: client.conn.current().unwrap().welcome().session,
            streams: client.remote.resume_streams(),
        };
        let (connection, served) = self.connect(Link::pipe().unwrap(), Some(resume));
        assert!(client.conn.reconnected(connection), "a fresh session");
        served
    }
}

#[derive(Clone)]
pub struct Client {
    pub conn: Conn,
    pub remote: RemoteHost,
}

impl Client {
    /// Waits until the client has seen its link go.
    pub fn until_lost(&self) {
        while self.conn.current().unwrap().mux().lost().is_none() {
            thread::yield_now();
        }
    }

    /// Drops the link now.
    pub fn hang_up(&self) {
        self.conn.current().unwrap().shutdown();
    }
}

/// A FIFO in `dir`.
pub fn fifo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let made = Command::new("mkfifo").arg(&path).status().unwrap();
    assert!(made.success());
    path
}

/// What `seq 1 n` writes.
pub fn seq(n: u32) -> String {
    (1..=n).map(|i| format!("{i}\n")).collect()
}
