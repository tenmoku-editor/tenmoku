//! A process's bodies (D § 5's `ProcessHost`, § 2.2, § 3): programs run on
//! the host for a remote window's runs, tests, test lenses, formatters and
//! notebook kernels.
//!
//! `Open{Process}` on channel 0 starts the program on the host, in the
//! session, and claims a dynamic channel of its own for it; a program whose
//! stderr is piped apart from its stdout gets a second one for that. The
//! reply to the `Open` is the usual [`crate::Opened`], then `End(Ok)`; a
//! program that can't start ends it with the host's error, and no channel.
//!
//! On the program's channel the host's first body is [`ProcStarted`], in
//! postcard, so the client knows the program before any of its output.
//! Everything after it is raw `Data` (§ 2.2's opaque payloads): the host's
//! direction carries stdout's bytes and ends `Ok` at its end, the client's
//! carries stdin's and ending it closes stdin. A client that cancels the
//! host's direction has let go of stdout, which the host then closes, as
//! dropping a local pipe's reader does. The stderr channel carries stderr's
//! bytes the same way, one way only.
//!
//! Everything else about a program goes on channel 5, process control
//! ([`ProcessOp`], answered in [`ProcessData`]), and names it by its
//! [`ProcId`]: whether and how it exited, its signals, and the waits that
//! reap it. Its id is the session's, never reused, so a signal sent late
//! reaches nothing rather than a later program given the same pid. The
//! program belongs to the session, not the link (D § 3): a lost link
//! leaves it running until the client lets it go or the session is torn
//! down (TERM, then KILL, to its process group).
//!
//! What a lost link does to its stdio depends on the open:
//!
//! - Plain channels belong to the link: the pipes are held open, unread,
//!   so a program that writes blocks once its pipe is full.
//! - Resumable ones ([`ProcOpen::resumable`]) belong to the session: both
//!   ends make the program's channel, and its stderr channel, a
//!   [`crate::ResumableStream`]. The host goes on reading the program's
//!   output for the session's grace, keeping what the client hasn't
//!   acknowledged, up to 8 MiB per stream (§ 3), and the next link of the
//!   session resumes each channel from the client's `recv_next` (§ 7).
//!   Past the cap the oldest output goes, the program running on, and the
//!   resume answers with a `Gap` of the bytes lost. The client's input
//!   resumes the same way, from the host's `recv_next`.

use crate::PathBytes;
use serde::{Deserialize, Serialize};

/// `OpenTarget::Process`: fe-host's `ProcSpec`. Names, arguments and
/// environment are the unix `OsStr` bytes, so none need be UTF-8.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcOpen {
    /// Looked up on the `PATH` in `env` if it sets one, else on the host's,
    /// if it's a bare name.
    pub program: PathBytes,
    pub args: Vec<PathBytes>,
    /// Set over the host's environment.
    pub env: Vec<(PathBytes, PathBytes)>,
    /// Where it runs: absolute on the host.
    pub cwd: PathBytes,
    pub stdio: ProcStdio,
    /// The client makes the program's channels [`crate::ResumableStream`]s,
    /// so its stdio outlives a lost link for the session's grace and
    /// resumes on the next link. Otherwise they're plain streams, which
    /// belong to the link.
    pub resumable: bool,
}

/// fe-host's `ProcStdio`: which of the program's streams are piped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcStdio {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: ProcStderr,
}

/// fe-host's `ErrPipe`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcStderr {
    #[default]
    Null,
    /// A pipe of its own, on a channel of its own.
    Piped,
    /// Into stdout's pipe, on the program's channel.
    Stdout,
}

/// A program the session runs: its number there, never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcId(pub u64);

/// The first body on a program's channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcStarted {
    pub id: ProcId,
    /// Its process id on the host, which is its group's.
    pub pid: u32,
    /// The channel its stderr comes on, if that's piped apart.
    pub stderr: Option<u16>,
}

/// How a program ended: the status `waitpid` gives, as both ends' unix
/// `ExitStatus` holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcStatus(pub i32);

/// A signal for a program's process group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcSignal {
    /// `SIGTERM`.
    Terminate,
    /// `SIGKILL`.
    Kill,
    /// `SIGINT`.
    Interrupt,
}

/// A `Request` body on channel 5.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessOp {
    /// The file a bare name names on the host's login `PATH`:
    /// [`ProcessData::Path`].
    Which(PathBytes),
    /// The `PATH` the host's login shell has: [`ProcessData::Path`].
    LoginPath,
    /// Answers [`ProcessData::Status`] once the program has exited, which
    /// doesn't reap it: what it started may still run. Unknown, or reaped
    /// already, it ends `NotFound`.
    Exited(ProcId),
    /// Signals the program's group: [`ProcessData::Signalled`], false once
    /// it's reaped, when nothing is sent.
    Signal(ProcId, ProcSignal),
    /// Waits for the program to exit, kills what it left running, and reaps
    /// it: [`ProcessData::Status`].
    Wait(ProcId),
    /// Kills the group at once and reaps the program: its status.
    Kill(ProcId),
    /// `SIGTERM` to the group, `SIGKILL` if any of it still runs
    /// `grace_ms` later (a minute at most), and the program reaped: its
    /// status.
    Cancel { id: ProcId, grace_ms: u64 },
    /// The client has let the program go: what's left of it is killed and
    /// reaped, as dropping a local one does. `End` alone.
    Release(ProcId),
}

/// A `Data` body on channel 5.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessData {
    /// A file or a `PATH` on the host, or none.
    Path(Option<PathBytes>),
    Signalled(bool),
    Status(ProcStatus),
}
