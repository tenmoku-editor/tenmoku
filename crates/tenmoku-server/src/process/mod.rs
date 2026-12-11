//! Programs on the host (D § 5's `ProcessHost`, § 2.2, § 3), for a remote
//! window's runs, tests, test lenses, formatters and notebook kernels:
//! `Open{Process}` on channel 0 starts one in the session, on a dynamic
//! channel of its own, and channel 5 is process control (fe-remote-proto's
//! `process` module has the wire's rules).
//!
//! Each program is started through the session's `ProcessHost`
//! ([`crate::Hosts`]), fe-host's `LocalProcess` unless a test gives its
//! own: a process group of its own, kiln-core's `ProcessTree`. It belongs
//! to the session ([`Table`]), and ends with it at teardown: TERM, then
//! KILL to its group. Its pipes are spliced to its channels ([`pipes`]).
//! `which` and `login_path` answer from the same host, whose bare programs
//! are looked up on the login shell's `PATH`, as fe-lsp's `LoginPath`
//! finds it ([`crate::HostShell`]).

mod pipes;
mod table;

pub(crate) use table::Table;

use crate::forward::Channels;
use crate::services::{absolute, io_failure, on_a_thread};
use fe_host::{ErrPipe, Pipe, ProcSpec, ProcStdio, ProcessHost};
use fe_remote_proto::{
    Incoming, IoError, IoKind, Mux, Opened, PathBytes, ProcOpen, ProcSignal, ProcStarted,
    ProcStderr, ProcessData, ProcessOp, Status,
};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use table::Order;

/// The longest grace a cancel gets. A cancel can't be hurried for a
/// program that has left its group (its group's KILL misses it), so this
/// bounds how long a teardown can wait for one.
const LONGEST_GRACE: Duration = Duration::from_secs(60);

/// A session's programs, and the host that starts them.
pub(crate) struct Processes {
    pub(crate) table: Arc<Table>,
    pub(crate) host: Arc<dyn ProcessHost>,
}

/// Answers `Open{Process}` on a thread of its own, so starting the program
/// holds up no other request.
pub(crate) fn open(
    mux: &Arc<Mux>,
    channels: &Arc<Channels>,
    procs: &Arc<Processes>,
    incoming: Incoming,
    open: ProcOpen,
) {
    let (mux, channels, procs) = (mux.clone(), channels.clone(), procs.clone());
    let spawned = thread::Builder::new()
        .name("process-open".into())
        .spawn(move || start(&mux, &channels, &procs, incoming, &open));
    if let Err(e) = spawned {
        // The request went with the thread, and a request dropped
        // unanswered ends with an error.
        log!("can't start a program: {e}");
    }
}

fn start(mux: &Mux, channels: &Channels, procs: &Processes, incoming: Incoming, open: &ProcOpen) {
    let started = spec(open).and_then(|spec| procs.table.spawn(&*procs.host, spec));
    let started = match started {
        Ok(started) => started,
        Err(e) => {
            let _ = incoming.stream.end(io_failure(&e));
            return;
        }
    };
    let proc = started.proc;
    // From here on, a way out that names no channel to the client lets the
    // program go: nothing could reach it.
    let release = || proc.order(Order::Release, None);
    if incoming.stream.cancelled() {
        release();
        let _ = incoming.stream.end(Status::Cancelled);
        return;
    }
    let claimed = channels.claim(mux, false).and_then(|main| {
        let stderr = match started.stderr {
            Some(pipe) => Some((channels.claim(mux, false)?, pipe)),
            None => None,
        };
        Ok((main, stderr))
    });
    let (main, stderr) = match claimed {
        Ok(claimed) => claimed,
        Err(status) => {
            release();
            let _ = incoming.stream.end(status);
            return;
        }
    };
    // Ahead of everything else on the channel, which waits for the client
    // to claim it.
    let first = ProcStarted {
        id: proc.id,
        pid: proc.pid,
        stderr: stderr.as_ref().map(|(stream, _)| stream.chan()),
    };
    if main.send(&first).is_err() {
        return release();
    }
    let chan = main.chan();
    if incoming.stream.send(&Opened { chan }).is_err() || incoming.stream.end(Status::Ok).is_err() {
        return release();
    }
    if incoming.stream.cancelled() {
        // A cancel that came after `Opened` was queued may have dropped it
        // unsent, and then the client can't know the channel (as
        // `forward::connect` says).
        return release();
    }
    drop(incoming);
    pipes::splice(main, started.stdout, started.stdin, &proc);
    if let Some((stream, pipe)) = stderr {
        pipes::splice(stream, Some(pipe), None, &proc);
    }
}

/// `open` as fe-host's `ProcSpec`: its `cwd` must be absolute.
fn spec(open: &ProcOpen) -> std::io::Result<ProcSpec> {
    Ok(ProcSpec {
        program: os(&open.program),
        args: open.args.iter().map(os).collect(),
        env: (open.env.iter())
            .map(|(name, value)| (os(name), os(value)))
            .collect(),
        cwd: absolute(&open.cwd)?,
        stdio: ProcStdio {
            stdin: pipe(open.stdio.stdin),
            stdout: pipe(open.stdio.stdout),
            stderr: match open.stdio.stderr {
                ProcStderr::Null => ErrPipe::Null,
                ProcStderr::Piped => ErrPipe::Piped,
                ProcStderr::Stdout => ErrPipe::Stdout,
            },
        },
    })
}

fn os(bytes: &PathBytes) -> OsString {
    OsString::from_vec(bytes.0.clone())
}

fn pipe(piped: bool) -> Pipe {
    if piped { Pipe::Piped } else { Pipe::Null }
}

/// Answers a request on channel 5.
pub(crate) fn serve(procs: &Arc<Processes>, incoming: Incoming) {
    let op = match incoming.op::<ProcessOp>() {
        Ok(op) => op,
        Err(e) => {
            let _ = incoming.stream.end(Status::Error(IoError {
                kind: IoKind::InvalidData,
                message: e.to_string(),
            }));
            return;
        }
    };
    let table = &procs.table;
    match op {
        // The login shell runs the first time either is asked, which may
        // take seconds: off the accepting thread.
        ProcessOp::Which(program) => {
            let host = procs.host.clone();
            on_a_thread("process-which", incoming, move |incoming| {
                let found = host.which(OsStr::from_bytes(&program.0));
                reply(
                    &incoming,
                    &ProcessData::Path(found.as_deref().map(path_bytes)),
                );
            });
        }
        ProcessOp::LoginPath => {
            let host = procs.host.clone();
            on_a_thread("process-login-path", incoming, move |incoming| {
                let path = host.login_path();
                reply(
                    &incoming,
                    &ProcessData::Path(path.as_deref().map(path_bytes)),
                );
            });
        }
        ProcessOp::Exited(id) => match table.get(id) {
            Some(proc) => proc.watch(incoming.stream),
            None => drop(incoming.stream.end(table::not_found())),
        },
        ProcessOp::Signal(id, signal) => {
            let sent = table.get(id).is_some_and(|proc| match signal {
                ProcSignal::Terminate => proc.kill.terminate(),
                ProcSignal::Kill => proc.kill.kill(),
                ProcSignal::Interrupt => proc.kill.interrupt(),
            });
            reply(&incoming, &ProcessData::Signalled(sent));
        }
        ProcessOp::Wait(id) => order(table, id, Order::Wait, incoming),
        ProcessOp::Kill(id) => order(table, id, Order::Kill, incoming),
        ProcessOp::Cancel { id, grace_ms } => {
            let grace = Duration::from_millis(grace_ms).min(LONGEST_GRACE);
            let now = Instant::now();
            let deadline = now.checked_add(grace).unwrap_or(now);
            order(table, id, Order::Cancel(deadline), incoming);
        }
        ProcessOp::Release(id) => match table.get(id) {
            Some(proc) => proc.order(Order::Release, Some(incoming.stream)),
            // Reaped already: there's nothing left to let go.
            None => drop(incoming.stream.end(Status::Ok)),
        },
    }
}

fn order(table: &Table, id: fe_remote_proto::ProcId, order: Order, incoming: Incoming) {
    match table.get(id) {
        Some(proc) => proc.order(order, Some(incoming.stream)),
        None => drop(incoming.stream.end(table::not_found())),
    }
}

fn reply(incoming: &Incoming, data: &ProcessData) {
    if incoming.stream.send(data).is_ok() {
        let _ = incoming.stream.end(Status::Ok);
    }
}

fn path_bytes(path: &(impl AsRef<OsStr> + ?Sized)) -> PathBytes {
    PathBytes(path.as_ref().as_bytes().to_vec())
}
