//! The real-ssh end-to-end test (D § 1, § 4, § 13 phase 4): a connect through
//! the system `ssh` to a real sshd, which installs a `tenmoku-server` built
//! from this checkout, serves files over the protocol, and reuses the install
//! on the next connect.
//!
//! Everything else in this crate's tests runs over a child-stdio transport, so
//! nothing there covers ssh itself: the argv, the host's login shell reading
//! the bootstrap, the upload crossing a real pipe, or the server starting under
//! sshd rather than under cargo. `scripts/ci-sshd.sh` sets up a throwaway sshd
//! on 127.0.0.1 and exports what these tests need. Without
//! `TENMOKU_SSHD_E2E` they say why and pass, so `cargo nextest run` is
//! unaffected.

#![cfg(unix)]

mod common;

use common::{States, fixture, no_prompts, probe};
use fe_host::{FsHost, LocalFs};
use fe_remote_client::{
    Conn, ConnectError, Connector, RemoteHost, ServerSource, SshTransport, State, pack, testing,
};
use fe_remote_proto::{BUILD, Config as MuxConfig, Location, PathBytes};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What `scripts/ci-sshd.sh` exports.
struct Sshd {
    /// The ssh destination: an alias in the config the script generated.
    destination: String,
    /// Holds the `ssh` wrapper that adds `-F <that config>`, to go first on
    /// PATH. The client's option list is fixed (D § 1), so a port and an
    /// identity can only reach ssh through its config.
    ssh: PathBuf,
    /// A directory to make this test's host-side `XDG_CACHE_HOME` under.
    caches: PathBuf,
    /// A `tenmoku-server` built from this checkout: the handshake's strict
    /// build match (D § 2.5) takes no other.
    server: PathBuf,
}

/// The fixture, or `None` (with the reason) when this isn't running under
/// `scripts/ci-sshd.sh`.
fn sshd() -> Option<Sshd> {
    let Some(destination) = std::env::var_os("TENMOKU_SSHD_E2E") else {
        eprintln!(
            "SKIPPED: TENMOKU_SSHD_E2E names no ssh destination. \
             Run these through scripts/ci-sshd.sh, which starts a throwaway sshd."
        );
        return None;
    };
    // With a destination, the rest must be there too: a half-set fixture is a
    // broken run, not a reason to skip.
    let needed = |key: &str| -> PathBuf {
        PathBuf::from(std::env::var_os(key).unwrap_or_else(|| {
            panic!("TENMOKU_SSHD_E2E is set, so {key} must be too (scripts/ci-sshd.sh sets both)")
        }))
    };
    Some(Sshd {
        destination: destination.to_string_lossy().into_owned(),
        ssh: needed("TENMOKU_SSHD_E2E_SSH"),
        caches: needed("TENMOKU_SSHD_E2E_CACHE"),
        server: needed("TENMOKU_SSHD_E2E_SERVER"),
    })
}

impl Sshd {
    /// A host-side cache of this test's own, so tests install independently
    /// and can run in parallel. The script forwards `XDG_CACHE_HOME`.
    fn cache(&self, test: &str) -> PathBuf {
        let cache = self.caches.join(test);
        std::fs::create_dir_all(&cache).unwrap();
        cache
    }

    /// Where the bootstrap installs a dev server: `dev-<sha256[..12]>` of the
    /// binary's bytes (D § 4).
    fn install(&self, cache: &Path) -> PathBuf {
        let bytes = std::fs::read(&self.server).unwrap();
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        cache
            .join("tenmoku-server")
            .join(format!("dev-{}", &digest[..12]))
    }

    /// A connector as build `build`, installing under `cache`, for a project
    /// at `root`.
    fn connector(&self, build: &str, cache: &Path, root: &Path) -> Connector {
        let mut path = OsString::from(&self.ssh);
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let transport = SshTransport::new(self.destination.clone())
            .unwrap()
            .env("PATH", path)
            // Forwarded to the host by the config's SendEnv: the install goes
            // here, never in the real ~/.cache.
            .env("XDG_CACHE_HOME", cache);
        Connector {
            transport: Arc::new(transport),
            host: self.destination.clone(),
            location: Location {
                destination: self.destination.clone(),
                path: PathBytes(root.as_os_str().as_bytes().to_vec()),
            },
            source: ServerSource::Dev(self.server.clone()),
            mux: MuxConfig {
                build: build.into(),
                // The tests close the connection themselves; a heartbeat would
                // only add traffic to measure nothing.
                heartbeat: None,
                ..MuxConfig::default()
            },
            sign_in: testing::sign_in(&fixture(), cache.join("askpass"), no_prompts()),
        }
    }
}

/// A project to serve: a folder on this machine, which is also the host.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "alpha\n").unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    dir
}

#[test]
fn a_first_connect_installs_the_server_and_a_second_uploads_nothing() {
    let Some(sshd) = sshd() else { return };
    let cache = sshd.cache("install");
    let project = project();
    let archive = pack(&std::fs::read(&sshd.server).unwrap()).unwrap();

    let states = States::default();
    let connection = sshd
        .connector(BUILD, &cache, project.path())
        .connect(states.recorder())
        .expect("the first connect");
    assert_eq!(connection.welcome().build, BUILD);
    assert!(
        connection.log().contains("ssh"),
        "the log names the transport: {}",
        connection.log()
    );
    connection.close();

    // The upload's chunking is the fake transport's business (tests/dev_server.rs);
    // what matters here is that a real ssh session probed, uploaded the whole
    // archive, and started the server.
    let states = states.take();
    assert_eq!(
        &states[..2],
        &[State::Connecting, State::Probing(probe(false))],
        "{states:?}"
    );
    let uploads: Vec<&State> = (states.iter())
        .filter(|state| matches!(state, State::Uploading { .. }))
        .collect();
    assert_eq!(
        uploads.first(),
        Some(&&State::Uploading {
            sent: 0,
            total: archive.len() as u64
        }),
        "the upload starts at 0 of the archive's size"
    );
    assert_eq!(
        uploads.last(),
        Some(&&State::Uploading {
            sent: archive.len() as u64,
            total: archive.len() as u64
        }),
        "the whole archive is sent"
    );
    assert_eq!(
        &states[states.len() - 2..],
        &[State::Starting, State::Connected],
        "{states:?}"
    );

    // Installed where D § 4 says, executable, with the build it reports beside
    // it (the bootstrap writes that file after an install).
    let install = sshd.install(&cache);
    let server = install.join("tenmoku-server");
    let mode = std::os::unix::fs::MetadataExt::mode(&std::fs::metadata(&server).unwrap());
    assert_eq!(mode & 0o111, 0o111, "{} isn't executable", server.display());
    assert_eq!(
        std::fs::read_to_string(install.join("build"))
            .unwrap()
            .trim(),
        BUILD
    );

    // The second connect finds it and sends nothing.
    let again = States::default();
    let connection = sshd
        .connector(BUILD, &cache, project.path())
        .connect(again.recorder())
        .expect("the second connect");
    connection.close();
    assert_eq!(
        again.take(),
        [
            State::Connecting,
            State::Probing(probe(true)),
            State::Starting,
            State::Connected,
        ]
    );
}

#[test]
fn files_are_listed_and_read_through_a_real_ssh_connection() {
    let Some(sshd) = sshd() else { return };
    let cache = sshd.cache("files");
    let project = project();
    let root = std::fs::canonicalize(project.path()).unwrap();
    let connection = sshd
        .connector(BUILD, &cache, &root)
        .connect(|_| {})
        .expect("the connect");
    let host = RemoteHost::new(Conn::new(connection));

    // The host is this machine, so the local host is the oracle.
    for rel in ["a.txt", "src/main.rs"] {
        let path = root.join(rel);
        assert_eq!(
            host.read(&path).unwrap().0,
            LocalFs.read(&path).unwrap().0,
            "{rel}"
        );
    }
    let sorted = |mut entries: Vec<fe_host::DirEntry>| {
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    };
    for rel in ["", "src"] {
        let path = root.join(rel);
        assert_eq!(
            sorted(host.list_dir(&path).unwrap()),
            sorted(LocalFs.list_dir(&path).unwrap()),
            "{rel:?}"
        );
    }
    let missing = root.join("nowhere.txt");
    assert_eq!(
        host.read(&missing).unwrap_err().kind(),
        LocalFs.read(&missing).unwrap_err().kind()
    );
}

#[test]
fn a_client_of_another_build_is_refused_at_the_handshake() {
    let Some(sshd) = sshd() else { return };
    let cache = sshd.cache("build");
    let project = project();
    // A build string of the right shape (`<version>+<commit>`) and the wrong
    // value: the server must refuse it whatever binary it is (D § 2.5).
    let ours = "9.9.9+000000000000";
    // `err()`, not `expect_err`: a `Connection` is not `Debug`, and this must
    // not depend on it becoming one.
    let failed = sshd
        .connector(ours, &cache, project.path())
        .connect(|_| {})
        .err()
        .expect("a client of another build is refused");
    match &failed.error {
        ConnectError::DevServerBuild { theirs, ours: mine } => {
            assert_eq!((theirs.as_str(), mine.as_str()), (BUILD, ours));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        failed.log.contains("the handshake was refused"),
        "the log says what happened: {}",
        failed.log
    );
}
