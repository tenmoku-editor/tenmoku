//! Channel 7's bodies: the ports programs of the session listen on (§ 8,
//! "Detected").
//!
//! [`PortsOp::Watch`] is a request that stays open. Its first `Data` is the
//! session's listening ports now, sent at once, and each next one the whole
//! set again, sent when the host's look every [`PORTS_EVERY`] finds it
//! changed. Only TCP listeners owned by a process of the session's tree (its
//! programs, its ptys' shells, and everything they started) count, and only
//! those bound to loopback or to every address: a port a forward can reach
//! through the host's `127.0.0.1`. A cancel ends it.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How often the host looks at what the session listens on (§ 8).
pub const PORTS_EVERY: Duration = Duration::from_secs(2);

/// The most ports one report names: past them, the lowest ports are kept.
pub const PORTS_MOST: usize = 256;

/// A `Request` body on channel 7.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortsOp {
    /// Reports the session's listening ports, now and whenever they change,
    /// each `Data` a `Vec<Listening>` sorted by port, until `Cancel`.
    Watch,
}

/// One port a program of the session listens on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Listening {
    pub port: u16,
    pub bind: Bind,
    /// The process that listens: one of them, if several share the socket.
    pub pid: u32,
    /// Its command name (`node`), when the host knows it.
    pub process: Option<String>,
}

/// Which addresses a listener takes connections on. A port bound to both a
/// loopback and every address is [`Bind::Wildcard`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bind {
    /// `127.0.0.1`, any of `127/8`, or `::1`.
    Loopback,
    /// `0.0.0.0` or `::`.
    Wildcard,
}
