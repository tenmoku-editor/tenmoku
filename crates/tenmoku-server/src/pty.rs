//! `Open{Pty}` (D § 5's `PtyHost`, § 3): a shell on a new pty of this
//! host's, opened with alacritty_terminal's tty as a local terminal opens
//! one, and spoken to on a dynamic channel of its own in `PtyIn` and
//! `PtyOut` (fe-remote-proto's `pty` module has the wire's rules).
//!
//! The shell starts before any channel is claimed, so one that can't (a
//! `cwd` that isn't a directory the user can enter, a program that won't
//! run) fails the `Open` with nothing started. Then the channel's first
//! body says the shell's pid, and the `Open`'s reply names the channel.
//!
//! One thread per pty runs a loop on alacritty's `Poller`, woken by the
//! pty (output, room for input, the child's exit) and by the channel
//! (the client's bodies, and credit to send). Output is read only while
//! the channel has the credit to send it, so a client that stops reading
//! stops the shell's writes in turn; input is taken off the channel only
//! while little is waiting for the pty, so a shell that stops reading
//! holds the client's sends to the channel's window. Neither blocks the
//! other direction.
//!
//! Its environment gets the `tenmoku` command ([`crate::shim`]).
//!
//! The pty belongs to the link: the client ending its direction, a
//! cancel or a lost link hangs the shell up (SIGHUP) and reaps it, as
//! closing a local terminal does. Keeping it through the session's grace
//! and resuming its output is phase 9's (T1991).

use crate::forward::Channels;
use crate::shim::Shim;
use alacritty_terminal::tty::{self, ChildEvent, EventedPty as _, EventedReadWrite as _};
use fe_remote_proto::{
    Event, Incoming, IoError, Mux, Opened, PTY_BYTES, PtyIn, PtyOpen, PtyOut, PtySize, Status,
    StopSignal, Stream,
};
use polling::{Events, PollMode, Poller};
use rustix_openpty::rustix::termios::{Winsize, tcsetwinsize};
use std::ffi::CString;
use std::future::Future as _;
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;

// The keys alacritty's Unix `Pty` registers its data and its child's exit
// under. It doesn't export them; fe-terminal's loop names them again too.
const PTY_READ_WRITE_TOKEN: usize = 0;

/// The input taken off the channel and not yet written to the pty, past
/// which the channel isn't read until the shell reads some.
const INPUT_HELD: usize = 64 * 1024;

/// How many reads, at most, take the shell's last output once it has
/// exited: what a process it left behind writes after that is dropped, as
/// a local terminal's loop drops it.
const FINAL_READS: usize = 64;

/// The stop watcher's stack: it only waits.
pub(crate) const WATCH_STACK: usize = 64 * 1024;

/// Answers `Open{Pty}` on a thread of its own, which then runs the pty
/// until it ends, so starting the shell holds up no other request.
pub(crate) fn open(
    mux: &Arc<Mux>,
    channels: &Arc<Channels>,
    shim: &Arc<Shim>,
    incoming: Incoming,
    mut open: PtyOpen,
) {
    let (mux, channels, shim) = (mux.clone(), channels.clone(), shim.clone());
    let spawned = thread::Builder::new().name("pty".into()).spawn(move || {
        shim.provide(&mux, &mut open);
        serve(&mux, &channels, incoming, &open)
    });
    if let Err(e) = spawned {
        // The request went with the thread, and a request dropped
        // unanswered ends with an error.
        log!("can't open a pty: {e}");
    }
}

fn serve(mux: &Mux, channels: &Channels, incoming: Incoming, open: &PtyOpen) {
    let (pty, user) = match start(open) {
        Ok(started) => started,
        Err(e) => {
            let _ = incoming.stream.end(Status::Error(IoError::from(&e)));
            return;
        }
    };
    let pid = pty.child().id();
    // From here on, every way out drops the pty, which hangs the shell up.
    if incoming.stream.cancelled() {
        let _ = incoming.stream.end(Status::Cancelled);
        return;
    }
    let stream = match channels.claim(mux, false) {
        Ok(stream) => stream,
        Err(status) => {
            let _ = incoming.stream.end(status);
            return;
        }
    };
    let chan = stream.chan();
    // Ahead of everything else on the channel, which waits for the client
    // to claim it.
    if stream.send(&PtyOut::Started { pid }).is_err() {
        return;
    }
    if incoming.stream.send(&Opened { chan }).is_err() || incoming.stream.end(Status::Ok).is_err() {
        return;
    }
    if incoming.stream.cancelled() {
        // A cancel that came after `Opened` was queued may have dropped it
        // unsent, and then the client can't know the channel (as
        // `forward::connect` says): the shell is hung up.
        return;
    }
    drop(incoming);
    let poll = match Poller::new() {
        Ok(poll) => Arc::new(poll),
        Err(e) => {
            log!("can't run the pty on channel {chan}: {e}");
            return;
        }
    };
    // The client ending its direction, a cancel or a lost link wakes the
    // loop whatever it waits for: room in the pty for input it holds,
    // credit, or nothing at all.
    let stop = stream.hang_up_signal();
    let watching = (stop.clone(), poll.clone());
    let watched = thread::Builder::new()
        .name(format!("pty-stop-{chan}"))
        .stack_size(WATCH_STACK)
        .spawn(move || {
            let (stop, poll) = watching;
            if stop.wait() {
                let _ = poll.notify();
            }
        });
    if let Err(e) = watched {
        log!("can't watch the pty on channel {chan}: {e}");
        return;
    }
    let ended = Pump::new(pty, stream, poll, stop.clone()).run();
    stop.release();
    // The client's end goes first, then the shell, whose reaping can wait
    // on it. The user end is let go last, as a local terminal's is.
    let Ended { pty, stream } = ended;
    drop(stream);
    drop(pty);
    drop(user);
}

/// Starts `open`'s shell on a new pty: `(pty, its user end)`.
fn start(open: &PtyOpen) -> io::Result<(tty::Pty, OwnedFd)> {
    let cwd = open.cwd.to_path_buf();
    // alacritty's spawn ignores a failed `chdir`, which would run the shell
    // in the daemon's own directory.
    if !std::fs::metadata(&cwd)?.is_dir() {
        return Err(io::Error::new(
            ErrorKind::NotADirectory,
            format!("{} is not a directory", cwd.display()),
        ));
    }
    enterable(&cwd)?;
    let options = tty::Options {
        shell: (open.shell.clone()).map(|(program, args)| tty::Shell::new(program, args)),
        working_directory: Some(cwd),
        drain_on_exit: true,
        env: open.env.iter().cloned().collect(),
    };
    // Opened here rather than by `tty::new` so this side keeps the user end
    // until the loop stops: a child that exits at once can't then hang the
    // pty up before its output is read (fe-terminal's `LocalPty` has the
    // same reason).
    let pair = rustix_openpty::openpty(None, Some(&winsize(open.size)))?;
    let user = pair.user.try_clone()?;
    let pty = tty::from_fd(&options, 0, pair.controller, pair.user)?;
    Ok((pty, user))
}

/// Fails unless this host's user may enter `dir`. `access` asks without
/// changing this process's cwd.
fn enterable(dir: &Path) -> io::Result<()> {
    let path = CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    // SAFETY: `path` is a valid C string that outlives the call.
    if unsafe { libc::access(path.as_ptr(), libc::X_OK) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn winsize(size: PtySize) -> Winsize {
    Winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: size.cols.saturating_mul(size.cell_width),
        ws_ypixel: size.rows.saturating_mul(size.cell_height),
    }
}

/// What the loop gives back to be let go of, in order.
struct Ended {
    pty: tty::Pty,
    stream: Stream,
}

/// One pty's loop: the pty's bytes to the channel and the channel's to the
/// pty.
struct Pump {
    pty: tty::Pty,
    stream: Stream,
    poll: Arc<Poller>,
    /// Says when the client ends its direction or cancels, or the link is
    /// lost.
    stop: StopSignal,
    /// Taken off the channel, not yet written to the pty.
    input: Vec<u8>,
    /// A body waiting for the credit to send.
    output: Option<PtyOut>,
    exit: Exit,
}

/// Where the shell is.
#[derive(Clone, Copy)]
enum Exit {
    Running,
    /// It has exited with `code` (`None` for a signal), and its last
    /// output is being read, in at most `left` more reads.
    Draining {
        code: Option<i32>,
        left: usize,
    },
    /// Its exit is in `output`, or sent.
    Told,
}

impl Pump {
    fn new(pty: tty::Pty, stream: Stream, poll: Arc<Poller>, stop: StopSignal) -> Pump {
        Pump {
            pty,
            stream,
            poll,
            stop,
            input: Vec::new(),
            output: None,
            exit: Exit::Running,
        }
    }

    fn run(mut self) -> Ended {
        let waker = Waker::from(Arc::new(Notify(self.poll.clone())));
        let mut cx = Context::from_waker(&waker);
        let mut interest = polling::Event::readable(PTY_READ_WRITE_TOKEN);
        // SAFETY: the pty stays registered only while the loop owns it, and
        // is deregistered before it's handed back.
        let registered = unsafe { (self.pty).register(&self.poll, interest, PollMode::Level) };
        if registered.is_err() {
            return self.ended();
        }
        let mut events = Events::new();
        // Over when the shell's exit has been sent, or when the client is
        // gone or the channel can't be used, and the shell is hung up.
        while !self.step(&mut cx) {
            let (readable, writable) = (self.wants_output(), !self.input.is_empty());
            if (readable, writable) != (interest.readable, interest.writable) {
                interest.readable = readable;
                interest.writable = writable;
                if (self.pty)
                    .reregister(&self.poll, interest, PollMode::Level)
                    .is_err()
                {
                    break;
                }
            }
            events.clear();
            match self.poll.wait(&mut events, None) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = self.pty.deregister(&self.poll);
        self.ended()
    }

    fn ended(self) -> Ended {
        Ended {
            pty: self.pty,
            stream: self.stream,
        }
    }

    /// Whether the loop reads the pty now: not while output waits for
    /// credit, nor once the last of an exited shell's has been read.
    fn wants_output(&self) -> bool {
        self.output.is_none()
            && match self.exit {
                Exit::Running => true,
                Exit::Draining { left, .. } => left > 0,
                Exit::Told => false,
            }
    }

    /// Does what can be done without waiting, and says if the loop is over.
    fn step(&mut self, cx: &mut Context<'_>) -> bool {
        // Seen whatever the queues hold: input the shell doesn't read keeps
        // the channel unread, and the client's end with it.
        if self.stop.is_stopped() {
            return true;
        }
        // Input until the channel has no more, or the pty takes no more: a
        // write that makes room takes more at once, as no waker is set
        // while the hold is full.
        loop {
            let Ok(full) = self.take_input(cx) else {
                return true;
            };
            self.write_input();
            if !(full && self.input.len() < INPUT_HELD) {
                break;
            }
        }
        // Asked each time, which also empties the SIGCHLD pipe the poller
        // waits on: once the shell is reaped, its status is kept.
        if let Some(ChildEvent::Exited(status)) = self.pty.next_child_event()
            && let Exit::Running = self.exit
        {
            let code = status.and_then(|s| s.code());
            self.exit = Exit::Draining {
                code,
                left: FINAL_READS,
            };
        }
        let Ok(quiet) = self.pump_output(cx) else {
            return true;
        };
        match self.exit {
            Exit::Running => false,
            Exit::Draining { code, left } => {
                if self.output.is_some() || !(quiet || left == 0) {
                    return false;
                }
                // The shell's last output has gone: now its exit.
                self.output = Some(PtyOut::Exited(code));
                self.exit = Exit::Told;
                self.finish(cx)
            }
            Exit::Told => self.finish(cx),
        }
    }

    /// Sends the exit, then ends this direction: true once it's done, or
    /// can't be.
    fn finish(&mut self, cx: &mut Context<'_>) -> bool {
        match self.send(cx) {
            Poll::Ready(Ok(())) => {
                let _ = self.stream.end(Status::Ok);
                true
            }
            Poll::Ready(Err(())) => true,
            Poll::Pending => false,
        }
    }

    /// Takes the client's bodies off the channel while little input is
    /// waiting: `Ok(true)` if it stopped for the hold, with more maybe
    /// waiting and no waker set, `Ok(false)` once the channel had no more.
    /// `Err` when the client is gone, or sent what no client of this build
    /// sends.
    fn take_input(&mut self, cx: &mut Context<'_>) -> Result<bool, ()> {
        while self.input.len() < INPUT_HELD {
            match self.stream.poll_recv(cx) {
                Poll::Ready(Some(Event::Data(body))) => match self.stream.decode(&body) {
                    Ok(PtyIn::Input(bytes)) => self.input.extend(bytes),
                    Ok(PtyIn::Resize(size)) => {
                        // The kernel tells the shell (`SIGWINCH`). This
                        // fails only for a fd that isn't a pty's.
                        let _ = tcsetwinsize(self.pty.file(), winsize(size));
                    }
                    Err(e) => {
                        log!("a pty's client sent a bad body: {e}");
                        return Err(());
                    }
                },
                // The client ended its direction, or the link went.
                Poll::Ready(Some(Event::End(_)) | None) => return Err(()),
                Poll::Pending => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Writes what input the pty takes now.
    fn write_input(&mut self) {
        while !self.input.is_empty() {
            match self.pty.writer().write(&self.input) {
                Ok(n) => drop(self.input.drain(..n)),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                // Full: the loop waits until it's writable.
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                // Nothing reads it any more: the exit follows.
                Err(_) => return self.input.clear(),
            }
        }
    }

    /// Sends what output waits, then reads and sends more while the credit
    /// lasts. `Ok(true)` once a read found nothing more to read; `Err` when
    /// the channel can't be sent on.
    fn pump_output(&mut self, cx: &mut Context<'_>) -> Result<bool, ()> {
        let mut buf = [0; PTY_BYTES];
        loop {
            match self.send(cx) {
                Poll::Ready(Ok(())) => {}
                Poll::Ready(Err(())) => return Err(()),
                Poll::Pending => return Ok(false),
            }
            if !self.wants_output() {
                return Ok(false);
            }
            match self.pty.reader().read(&mut buf) {
                Ok(0) => return Ok(true),
                Ok(n) => {
                    self.output = Some(PtyOut::Output(buf[..n].to_vec()));
                    if let Exit::Draining { left, .. } = &mut self.exit {
                        *left -= 1;
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(true),
                // A pty with no user end left (it's held here, so not
                // yet): nothing more will come.
                Err(_) => return Ok(true),
            }
        }
    }

    /// Sends the body waiting in `output`, if there's credit for it now.
    fn send(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), ()>> {
        let Some(body) = &self.output else {
            return Poll::Ready(Ok(()));
        };
        let sent = pin!(self.stream.send_async(body)).poll(cx);
        match sent {
            Poll::Ready(Ok(())) => {
                self.output = None;
                Poll::Ready(Ok(()))
            }
            // Cancelled, or the link is lost.
            Poll::Ready(Err(_)) => Poll::Ready(Err(())),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// Wakes a poller, as a stream's waker.
pub(crate) struct Notify(pub(crate) Arc<Poller>);

impl Wake for Notify {
    fn wake(self: Arc<Self>) {
        let _ = self.0.notify();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let _ = self.0.notify();
    }
}

#[cfg(test)]
#[path = "pty_tests.rs"]
mod tests;
