//! Channel 7: the ports the session's programs listen on (D § 8,
//! "Detected"), for the client to offer to forward.
//!
//! A `Watch` looks every [`PORTS_EVERY`] at the TCP listeners of the
//! session's process tree, and sends the whole set whenever it differs from
//! the last it sent; the first look is sent at once, whatever it finds. The
//! tree grows from the session's [`Roots`]: its programs (`Open{Process}`)
//! and the shells of its link's ptys, with every process each of them
//! started, however deep. Only listeners bound to loopback or to every
//! address count, as only those take the connection a forward makes to the
//! host's `127.0.0.1`.
//!
//! How the host is asked is its own: `/proc/net/tcp{,6}` and each tree
//! process's `/proc/<pid>/fd` on Linux ([`linux`]), and `lsof -nP -iTCP
//! -sTCP:LISTEN` on macOS ([`macos`]). A session with no roots asks
//! nothing. A look that fails ends the request with why.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod parse_tests;

use crate::services::{io_failure, on_a_thread};
use fe_remote_proto::{
    Bind, Incoming, IoError, IoKind, Listening, PORTS_EVERY, PORTS_MOST, PortsOp, Status,
};
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

/// The deepest a process may be below a root and still be found.
const DEEPEST: usize = 256;

/// The pids a session's process tree grows from.
pub(crate) struct Roots {
    /// The session's programs' pids.
    programs: Box<dyn Fn() -> Vec<u32> + Send + Sync>,
    /// The shells of the link's ptys, while each runs.
    ptys: Mutex<Vec<u32>>,
}

impl Roots {
    pub(crate) fn new(programs: impl Fn() -> Vec<u32> + Send + Sync + 'static) -> Roots {
        Roots {
            programs: Box::new(programs),
            ptys: Mutex::new(Vec::new()),
        }
    }

    fn ptys(&self) -> MutexGuard<'_, Vec<u32>> {
        self.ptys.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds a pty's shell, until the [`Held`] is dropped.
    pub(crate) fn hold(self: &Arc<Self>, pid: u32) -> Held {
        self.ptys().push(pid);
        Held {
            roots: self.clone(),
            pid,
        }
    }

    pub(crate) fn pids(&self) -> Vec<u32> {
        let mut pids = (self.programs)();
        pids.extend(self.ptys().iter().copied());
        pids
    }
}

/// A pty's shell among the [`Roots`].
pub(crate) struct Held {
    roots: Arc<Roots>,
    pid: u32,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut ptys = self.roots.ptys();
        if let Some(i) = ptys.iter().position(|&pid| pid == self.pid) {
            ptys.swap_remove(i);
        }
    }
}

/// Answers a request on channel 7: a `Watch` runs on a thread of its own
/// until the client cancels it or the link goes.
pub(crate) fn serve(roots: &Arc<Roots>, incoming: Incoming) {
    if let Err(e) = incoming.op::<PortsOp>() {
        let _ = incoming.stream.end(Status::Error(IoError {
            kind: IoKind::InvalidData,
            message: e.to_string(),
        }));
        return;
    }
    let roots = roots.clone();
    on_a_thread("ports-service", incoming, move |incoming| {
        watch(&roots, incoming, PORTS_EVERY);
    });
}

fn watch(roots: &Roots, incoming: Incoming, every: Duration) {
    let stream = incoming.stream;
    let stop = stream.stop_signal();
    let pause = Arc::new(Pause::default());
    let waiting = (stop.clone(), pause.clone());
    let watched = thread::Builder::new()
        .name("ports-stop".into())
        .stack_size(crate::pty::WATCH_STACK)
        .spawn(move || {
            let (stop, pause) = waiting;
            if stop.wait() {
                pause.stop();
            }
        });
    if let Err(e) = watched {
        let _ = stream.end(io_failure(&e));
        return;
    }
    let mut sent: Option<Vec<Listening>> = None;
    let ended = loop {
        let now = match listening(&roots.pids()) {
            Ok(now) => now,
            Err(e) => break Some(io_failure(&e)),
        };
        if sent.as_ref() != Some(&now) {
            if stream.send(&now).is_err() {
                break stream.cancelled().then_some(Status::Cancelled);
            }
            sent = Some(now);
        }
        if pause.sleep(every) {
            break stream.cancelled().then_some(Status::Cancelled);
        }
    };
    stop.release();
    if let Some(status) = ended {
        let _ = stream.end(status);
    }
}

/// A sleep a stop ends early.
#[derive(Default)]
struct Pause {
    stopped: Mutex<bool>,
    changed: Condvar,
}

impl Pause {
    fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_all();
    }

    /// Waits `wait`, or until stopped: true then.
    fn sleep(&self, wait: Duration) -> bool {
        let stopped = self.stopped.lock().unwrap_or_else(|e| e.into_inner());
        let (stopped, _) = (self.changed)
            .wait_timeout_while(stopped, wait, |stopped| !*stopped)
            .unwrap_or_else(|e| e.into_inner());
        *stopped
    }
}

/// The TCP ports the process tree under `roots` listens on, on loopback or
/// every address: sorted by port, one each, at most [`PORTS_MOST`].
pub(crate) fn listening(roots: &[u32]) -> io::Result<Vec<Listening>> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    Ok(merged(host_listening(roots)?))
}

#[cfg(target_os = "linux")]
fn host_listening(roots: &[u32]) -> io::Result<Vec<Listening>> {
    linux::listening(roots)
}

#[cfg(target_os = "macos")]
fn host_listening(roots: &[u32]) -> io::Result<Vec<Listening>> {
    macos::listening(roots)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn host_listening(_: &[u32]) -> io::Result<Vec<Listening>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "this tenmoku-server can't list listening ports on this system",
    ))
}

/// One per port, sorted, at most [`PORTS_MOST`]: a port bound to every
/// address as well as loopback (IPv4 and IPv6, say) is [`Bind::Wildcard`].
fn merged(mut found: Vec<Listening>) -> Vec<Listening> {
    found.sort_by_key(|l| (l.port, l.bind != Bind::Wildcard, l.pid));
    found.dedup_by_key(|l| l.port);
    found.truncate(PORTS_MOST);
    found
}

/// How a listener bound to `ip` takes connections: `None` for an address
/// a forward to the host's loopback doesn't reach.
fn bind_of(ip: IpAddr) -> Option<Bind> {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    if ip.is_loopback() {
        Some(Bind::Loopback)
    } else if ip.is_unspecified() {
        Some(Bind::Wildcard)
    } else {
        None
    }
}

/// `roots` and every process below them, by each process's parent.
fn tree(roots: &[u32], parents: &HashMap<u32, u32>) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&pid, &parent) in parents {
        children.entry(parent).or_default().push(pid);
    }
    let mut found: HashSet<u32> = roots.iter().copied().collect();
    let mut level: Vec<u32> = roots.to_vec();
    for _ in 0..DEEPEST {
        let next: Vec<u32> = (level.iter())
            .filter_map(|pid| children.get(pid))
            .flatten()
            .copied()
            .filter(|pid| found.insert(*pid))
            .collect();
        if next.is_empty() {
            break;
        }
        level = next;
    }
    found
}
