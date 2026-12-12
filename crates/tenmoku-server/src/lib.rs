//! The remote development server (docs/decisions/j8wvgszah0-remote-development.md
//! § 3), Linux and macOS only.
//!
//! `tenmoku-server daemon` holds the sessions of one host, user and build
//! ([`Daemon`]). `tenmoku-server --stdio`, which ssh runs, connects to it,
//! starting it if need be, and splices its stdio to the daemon's socket
//! ([`stdio::attach`]). Each link is one client window's session. A session
//! whose link drops waits [`Config::grace`] for its client, keeping its
//! resumable ptys running, then its process groups and ptys are torn down,
//! and the daemon exits [`Config::linger`] after its last session. A client
//! that comes back within the grace resumes the session, and its ptys'
//! output from the byte it last read (D § 7).
//!
//! [`serve`] runs one session over any link, so a client's tests can run a
//! server in-process without the binary.
//!
//! Pings are answered on the control channel, and `Open{Tcp}` connects to
//! one of the host's loopback ports and relays it over a bulk channel of
//! its own, for the client's port forwards (D § 8). `Open{Pty}` starts a
//! shell on a new pty and speaks to it on a channel of its own, for the
//! client's terminals and tasks (D § 5), which outlives the link when the
//! client asks for a resumable one, with a `tenmoku` command on its
//! `PATH` that opens files in the client's window ([`shim`], D § 6).
//! `Open{Process}` starts a program in the session, on a channel of its
//! own, and channel 5 is its control: the session owns its programs, and
//! tears them down with it (D § 3, § 5). The fixed service channels serve
//! fe-host's `FsHost`, `WatchHost` and `SearchHost` from the session's
//! [`Hosts`] (D § 2.2, § 5), channel 6 the daemon's pairing rooms,
//! [`Config::rooms`], to every session on it, and channel 7 the ports the
//! session's programs and ptys listen on, every 2 s (D § 8, "Detected").

#![cfg(unix)]

macro_rules! log {
    ($($arg:tt)*) => {
        $crate::log_line(format_args!($($arg)*))
    };
}

pub mod clock;
mod convert;
mod daemon;
mod forward;
mod paths;
mod ports;
mod process;
mod pty;
mod server;
mod services;
pub mod shim;
pub mod stdio;
#[cfg(feature = "test-support")]
pub mod testing;

pub use daemon::{Daemon, socket_link};
pub use paths::Paths;
pub use server::{SessionInfo, Snapshot, TERM_WAIT, TornDown};
pub use services::{FS_WORKERS, HostShell, Hosts};
pub use shim::ShimConfig;

use clock::Clock;
use fe_remote_proto::{HandshakeError, Link, SessionToken};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a session waits for its client after the link drops, its
/// resumable ptys running meanwhile (D § 3).
pub const GRACE: Duration = Duration::from_secs(10 * 60);
/// How long the daemon stays after its last session ends (D § 3).
pub const LINGER: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Config {
    /// The protocol, build and window the handshake goes by. The server
    /// doesn't ping: the client does, and the server answers (D § 2.5).
    pub mux: fe_remote_proto::Config,
    pub grace: Duration,
    pub linger: Duration,
    /// The time the grace, the teardown and the linger read.
    pub clock: Clock,
    /// Makes each new session's hosts: [`Hosts::local`], unless a test
    /// gives its own.
    pub hosts: Arc<dyn Fn() -> Hosts + Send + Sync>,
    /// The `tenmoku` command ptys get; `None` for none.
    pub shim: Option<ShimConfig>,
    /// The pairing rooms channel 6 serves (live pairing § 2.4). One per
    /// daemon, as the daemon has one `Config`: its sessions that join the
    /// same folder meet in one room.
    pub rooms: Arc<dyn fe_collab::RoomHost>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            mux: fe_remote_proto::Config {
                heartbeat: None,
                ..fe_remote_proto::Config::default()
            },
            grace: GRACE,
            linger: LINGER,
            clock: Clock::System,
            hosts: Arc::new(Hosts::local),
            shim: None,
            rooms: Arc::new(fe_collab::LocalRooms::new()),
        }
    }
}

/// Serves one session over `link` until the link is lost, and then ends it
/// at once, for nothing else can reach it to resume it. Refuses a `Hello`
/// of another protocol or build, as the daemon does.
pub fn serve(link: Link, config: Config) -> Result<SessionToken, HandshakeError> {
    let shared = server::Shared::new(Config {
        grace: Duration::ZERO,
        ..config
    });
    let served = shared.serve_link(link, || {});
    shared.reap(None);
    served
}

#[doc(hidden)]
pub fn log_line(args: fmt::Arguments<'_>) {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    eprintln!(
        "tenmoku-server[{}] {}.{:03}: {args}",
        std::process::id(),
        at.as_secs(),
        at.subsec_millis()
    );
}
