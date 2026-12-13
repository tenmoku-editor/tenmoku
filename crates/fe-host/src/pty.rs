//! [`PtyHost`]: a shell on a pseudo-terminal of a host's, as a terminal
//! session runs it (D § 5).
//!
//! Its local impl is fe-terminal's `LocalPty`, the pty `Terminal::spawn`
//! opened itself before there was a seam: alacritty_terminal's, which this
//! crate can't name, so it comes back as [`PtyEnds::Native`] for the code
//! that opened it to drive. A pty reached through a stream, as a remote
//! host's will be, comes back as [`PtyEnds::Stream`], which fe-terminal
//! drives with the same loop.

use std::{any::Any, collections::HashMap, fmt, io, path::Path};

#[cfg(unix)]
use std::{os::unix::net::UnixStream, process::ExitStatus};

/// A pty's size: its grid in cells, and a cell's size in pixels (programs
/// can ask for the window's).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PtySize {
    pub rows: u16,
    pub cols: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

/// A host's ptys. [`PtyHost::open`] blocks for as long as starting the
/// shell takes, as `Terminal::spawn` did.
pub trait PtyHost: Send + Sync {
    /// Starts `shell` (a program and its arguments; `None` is the host's
    /// login shell) in the directory `cwd` on a new pty of `size`, its
    /// environment the one it inherits with `env` over it. Fails, starting
    /// nothing, when `cwd` isn't a directory the host can enter or the
    /// shell won't start.
    fn open(
        &self,
        shell: Option<(String, Vec<String>)>,
        cwd: &Path,
        env: HashMap<String, String>,
        size: PtySize,
    ) -> io::Result<PtyIo>;
}

/// A shell running on a pty, from [`PtyHost::open`]: what a terminal reads
/// its output from and writes its input to, resizes, hears the exit of and
/// hangs up (D § 5's `read`, `write`, `resize`, `exited` and `kill`).
pub struct PtyIo {
    /// The shell's process id on its host.
    pub pid: u32,
    pub ends: PtyEnds,
}

impl fmt::Debug for PtyIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ends = match self.ends {
            PtyEnds::Native(_) => "Native",
            #[cfg(unix)]
            PtyEnds::Stream(_) => "Stream",
        };
        (f.debug_struct("PtyIo"))
            .field("pid", &self.pid)
            .field("ends", &ends)
            .finish()
    }
}

/// How a terminal reaches an open pty.
pub enum PtyEnds {
    /// A pty this machine opened, which only the code that opened it can
    /// drive: the local impl's (fe-terminal's `LocalPty`), whose pty is
    /// alacritty_terminal's, which reads, writes, resizes and reaps it.
    /// Dropping it hangs the shell up.
    Native(Box<dyn Any + Send>),
    /// A pty reached through a stream: the shape of a remote host's, whose
    /// connection feeds one end of a socketpair (D § 5).
    #[cfg(unix)]
    Stream(PtyStream),
}

/// A pty reached through sockets (D § 5): its output read from, and its
/// input written to, [`PtyStream::io`], and its exit heard on
/// [`PtyStream::exited`]. The far ends are the host's side's, which writes
/// all the shell's output before saying it exited.
#[cfg(unix)]
pub struct PtyStream {
    /// The shell's output to read, and the input to write it: one end of a
    /// socketpair (`read` and `write`).
    pub io: UnixStream,
    /// Readable once the shell has exited, its output all written to `io`
    /// first, or once the host's side has gone: then
    /// [`PtyControl::exit_status`] says how it ended (`exited`).
    pub exited: UnixStream,
    /// Resizes, the exit's status, and the hang-up (`resize`, `kill`).
    pub control: Box<dyn PtyControl>,
}

/// What a terminal asks of a [`PtyStream`]'s host, besides its bytes.
#[cfg(unix)]
pub trait PtyControl: Send {
    /// Tells the pty its new size, and the shell (`SIGWINCH`).
    fn resize(&mut self, size: PtySize);

    /// How the shell ended, once [`PtyStream::exited`] is readable: `None`
    /// when a signal ended it or it's unknown (the host's side has gone).
    fn exit_status(&mut self) -> Option<ExitStatus>;

    /// Hangs the shell up, as closing its terminal does: a shell that has
    /// already exited is left as it is. The terminal calls it when it
    /// drops the pty.
    fn kill(&mut self);

    /// Has `watch` told what becomes of the pty's link, from a thread of
    /// the host's, in order and in step with [`PtyStream::io`]: when it's
    /// called, the output that came before the notice has all been written
    /// there, and none after it is until `watch` returns. So one that waits
    /// for its terminal to read `io` dry knows where a
    /// [`LinkNotice::Gap`] falls. Register it right after the open: until
    /// there's a watch, a notice waits for it, and the output after the
    /// notice does too, so none is missed. A host with no link to lose
    /// keeps this default, which tells nothing.
    fn watch_link(&mut self, watch: LinkWatch) {
        drop(watch);
    }

    /// Has `watch` told of the link as soon as the host knows of it, not in
    /// step with the output: [`LinkNotice::Reconnecting`],
    /// [`LinkNotice::Resumed`] and [`LinkNotice::Ended`], never a gap. For a
    /// terminal to stop taking input at once, however much output still
    /// waits ahead of [`PtyControl::watch_link`]'s notice. Called from a
    /// thread of the host's, which `watch` must not hold up. A link lost
    /// before it's registered is told as it is, on the caller's thread: its
    /// [`LinkNotice::Reconnecting`], and what came of it since. The default
    /// tells nothing.
    fn watch_link_now(&mut self, watch: LinkWatch) {
        drop(watch);
    }
}

/// What [`PtyControl::watch_link`] calls.
#[cfg(unix)]
pub type LinkWatch = Box<dyn FnMut(LinkNotice) + Send>;

/// What became of the link a [`PtyStream`] is reached over.
#[cfg(unix)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LinkNotice {
    /// The link is lost. The shell runs on, and what's typed meanwhile is
    /// held, up to a window of it, past which writes to [`PtyStream::io`]
    /// wait.
    Reconnecting,
    /// A new link took the pty up: its output goes on where it stopped,
    /// unless a [`LinkNotice::Gap`] follows.
    Resumed,
    /// The host couldn't keep all the output made while the link was down:
    /// `lost` bytes of its stream (a little more than the terminal's bytes,
    /// for their framing) are gone from this point of the output. The
    /// program has been asked to redraw.
    Gap { lost: u64 },
    /// The pty was lost with the link: its session is gone, or no
    /// connection is coming. No exit status follows.
    Ended,
}
