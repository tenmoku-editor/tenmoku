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
//! The client ending its direction or a cancel hangs the shell up
//! (SIGHUP) and reaps it, as closing a local terminal does. What a lost
//! link does depends on the open:
//!
//! - A plain channel belongs to the link, and a lost link hangs the shell
//!   up too.
//! - A resumable one ([`PtyOpen::resumable`], D § 7) belongs to the
//!   session. The shell keeps running for the session's grace, and its
//!   output collects in the channel's resend buffer, up to [`PTY_KEPT`]
//!   past what the client acknowledged, the oldest going past that. The
//!   session's next link resumes the channel ([`crate::server`]). A grace
//!   that ends tears the shell down with the session: TERM to its group,
//!   KILL [`crate::TERM_WAIT`] later ([`Control`]). After a resume that
//!   lost output (a `Gap`), the client's next resize to the size the pty
//!   has already toggles the size, so the program gets `SIGWINCH` and
//!   redraws.

use crate::forward::Channels;
use crate::ports::Roots;
use crate::server::Shared;
use crate::shim::Shim;
use alacritty_terminal::tty::{self, ChildEvent, EventedPty as _, EventedReadWrite as _};
use fe_remote_proto::{
    Event, FrameError, Incoming, IoError, IoKind, Mux, MuxError, Opened, PTY_BYTES, PtyIn, PtyOpen,
    PtyOut, PtySize, ResumableStream, ResumeHandle, SessionToken, Status, StopSignal, Stream,
    StreamEvent,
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::Duration;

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

/// How often a resumable pty's loop looks for the client's cancel while
/// the input it holds keeps it from reading the channel.
const CANCEL_LOOK: Duration = Duration::from_millis(100);

/// The key a resumable pty's [`ExitWatch`] wakes its loop with.
const EXIT_TOKEN: usize = 1;

/// How often a resumable pty's loop looks for its shell's exit where
/// nothing can watch for it.
const EXIT_LOOK: Duration = Duration::from_millis(100);

/// The stop watcher's stack: it only waits.
pub(crate) const WATCH_STACK: usize = 64 * 1024;

/// The most of a resumable pty's output kept for the client past what it
/// has acknowledged, while the link is down (D § 3, § 7).
pub(crate) const PTY_KEPT: usize = 1 << 20;

/// Where an `Open{Pty}` came from: the session, and the link of it the
/// request came on. A resumable pty is kept by the session.
#[derive(Clone)]
pub(crate) struct Owner {
    pub(crate) shared: Arc<Shared>,
    pub(crate) session: SessionToken,
    pub(crate) conn: u64,
}

/// Answers `Open{Pty}` on a thread of its own, which then runs the pty
/// until it ends, so starting the shell holds up no other request.
pub(crate) fn open(
    mux: &Arc<Mux>,
    channels: &Arc<Channels>,
    shim: &Arc<Shim>,
    owner: &Owner,
    roots: &Arc<Roots>,
    incoming: Incoming,
    mut open: PtyOpen,
) {
    let (mux, channels, shim, owner) = (mux.clone(), channels.clone(), shim.clone(), owner.clone());
    let roots = roots.clone();
    let spawned = thread::Builder::new().name("pty".into()).spawn(move || {
        shim.provide(&mux, &mut open);
        serve(&mux, &channels, &owner, &roots, incoming, &open)
    });
    if let Err(e) = spawned {
        // The request went with the thread, and a request dropped
        // unanswered ends with an error.
        log!("can't open a pty: {e}");
    }
}

fn serve(
    mux: &Mux,
    channels: &Channels,
    owner: &Owner,
    roots: &Arc<Roots>,
    incoming: Incoming,
    open: &PtyOpen,
) {
    let (pty, user) = match start(open) {
        Ok(started) => started,
        Err(e) => {
            let _ = incoming.stream.end(Status::Error(IoError::from(&e)));
            return;
        }
    };
    let pid = pty.child().id();
    // The shell, and what it starts, are the session's while it runs: the
    // ports they listen on are offered (D § 8).
    let _root = roots.hold(pid);
    // From here on, every way out drops the pty, which hangs the shell up.
    if incoming.stream.cancelled() {
        let _ = incoming.stream.end(Status::Cancelled);
        return;
    }
    let poll = match Poller::new() {
        Ok(poll) => Arc::new(poll),
        Err(e) => {
            let _ = incoming.stream.end(Status::Error(IoError::from(&e)));
            return;
        }
    };
    let control = Arc::new(Control::new(poll.clone(), pid));
    let claimed = if open.resumable {
        (channels.claim_resumable(mux, PTY_KEPT)).and_then(|stream| {
            let kept = Kept {
                handle: stream.handle(),
                control: control.clone(),
            };
            if owner.shared.keep_pty(owner.session, owner.conn, kept) {
                Ok(Channel::Kept(stream))
            } else {
                Err(Status::Error(IoError {
                    kind: IoKind::Other,
                    message: "the session has moved to another link".into(),
                }))
            }
        })
    } else {
        channels.claim(mux, false).map(Channel::Link)
    };
    let channel = match claimed {
        Ok(channel) => channel,
        Err(status) => {
            let _ = incoming.stream.end(status);
            return;
        }
    };
    #[cfg(feature = "test-support")]
    if open.resumable {
        crate::testing::kept_pty_pause();
    }
    let chan = channel.chan();
    // From here on, a resumable pty is the session's, and every way out
    // goes through the teardown below, which honours the session's TERM.
    // Ahead of everything else on the channel, which waits for the client
    // to claim it.
    let told = channel.send(&PtyOut::Started { pid }).is_ok()
        && incoming.stream.send(&Opened { chan }).is_ok()
        && incoming.stream.end(Status::Ok).is_ok()
        // A cancel that came after `Opened` was queued may have dropped it
        // unsent, and then the client can't know the channel (as
        // `forward::connect` says): the shell is hung up.
        && !incoming.stream.cancelled();
    drop(incoming);
    let ended = if told {
        pump(pty, channel, &poll, &control, open.size)
    } else {
        Some(Ended {
            pty,
            channel,
            client_gone: true,
            failed: None,
        })
    };
    let Some(Ended {
        mut pty,
        mut channel,
        mut client_gone,
        failed,
    }) = ended
    else {
        return;
    };
    if let Some(e) = failed {
        // Not left looking live: the client would otherwise wait on it.
        log!("the pty on channel {chan} failed: {e}");
        channel.end(Status::Error(IoError::from(&e)));
        client_gone = true;
    }
    // The client's end goes first, then the shell, whose reaping can wait
    // on it. The user end is let go last, as a local terminal's is.
    //
    // A resumable pty's shell stays unreaped, holding its group's id, until
    // the client is done with the pty, the session lets go of it, or the
    // session's KILL has gone to every member of the group left: one whose
    // shell exited early, or went at the session's TERM, included.
    if let Channel::Kept(_) = channel {
        client_gone = hold(&mut pty, &mut channel, &poll, &control, client_gone);
    } else {
        control.release(true);
    }
    drop(channel);
    drop(pty);
    drop(user);
    // A resumable pty whose client is done with it, or that it never
    // learnt of, goes from the session.
    if client_gone && open.resumable {
        owner.shared.forget_pty(owner.session, &control);
    }
}

/// Runs the pty's loop. `None` if a plain channel's watcher can't start,
/// and then the pty has been dropped.
fn pump(
    pty: tty::Pty,
    channel: Channel,
    poll: &Arc<Poller>,
    control: &Arc<Control>,
    size: PtySize,
) -> Option<Ended> {
    let chan = channel.chan();
    // A plain channel's client ending its direction, a cancel or a lost
    // link wakes the loop whatever it waits for: room in the pty for input
    // it holds, credit, or nothing at all. A resumable one's session wakes
    // it through `control`.
    let stop = match &channel {
        Channel::Link(stream) => {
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
                // A plain pty isn't the session's: dropping it reaps.
                log!("can't watch the pty on channel {chan}: {e}");
                control.release(true);
                return None;
            }
            Some(stop)
        }
        Channel::Kept(_) => None,
    };
    let ended = Pump::new(
        pty,
        channel,
        poll.clone(),
        stop.clone(),
        control.clone(),
        size,
    )
    .run();
    if let Some(stop) = stop {
        stop.release();
    }
    Some(ended)
}

/// Keeps a resumable pty's shell unreaped until [`Control::let_shell_go`]
/// lets it go: reads and drops what the pty's programs write, so one that writes
/// as it handles the TERM isn't held up, and what the client sends, looking
/// for its end. Says whether the client is gone.
fn hold(
    pty: &mut tty::Pty,
    channel: &mut Channel,
    poll: &Arc<Poller>,
    control: &Control,
    mut client_gone: bool,
) -> bool {
    // SAFETY: the pty's fd is deleted from the poller before this returns,
    // and the pty outlives the call.
    let added = unsafe {
        poll.add_with_mode(
            pty.file(),
            polling::Event::readable(PTY_READ_WRITE_TOKEN),
            PollMode::Level,
        )
    };
    let waker = Waker::from(Arc::new(Notify(poll.clone())));
    let mut cx = Context::from_waker(&waker);
    let mut buf = [0; PTY_BYTES];
    let mut events = Events::new();
    loop {
        if added.is_ok() {
            while let Ok(n) = pty.reader().read(&mut buf)
                && n > 0
            {}
        }
        while !client_gone {
            match channel.poll_body(&mut cx) {
                Poll::Ready(Some(_)) => {}
                Poll::Ready(None) => client_gone = true,
                Poll::Pending => break,
            }
        }
        client_gone |= channel.cancelled();
        if control.let_shell_go(client_gone) {
            break;
        }
        events.clear();
        // The pty, the client, or the session's poke wakes it; a cancel
        // nothing tells of is looked for now and then.
        #[cfg(feature = "test-support")]
        let start = crate::testing::injected_hold_poll_failure();
        #[cfg(not(feature = "test-support"))]
        let start: io::Result<()> = Ok(());
        let wait = start.and_then(|()| poll.wait(&mut events, Some(CANCEL_LOOK)));
        if wait.is_err_and(|e| e.kind() != ErrorKind::Interrupted) {
            // Nothing wakes it now, but the shell still goes only when
            // `let_shell_go` lets it: until then the loop looks now and then.
            thread::sleep(CANCEL_LOOK);
        }
    }
    if added.is_ok() {
        let _ = poll.delete(pty.file());
    }
    client_gone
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

/// A resumable pty, as its session keeps it: the handle its next link
/// resumes the channel with, and its [`Control`].
pub(crate) struct Kept {
    pub(crate) handle: ResumeHandle,
    pub(crate) control: Arc<Control>,
}

/// What the session does to a pty's shell and loop from outside it.
pub(crate) struct Control {
    poll: Arc<Poller>,
    shell: Mutex<Shell>,
    /// The session let go of it: the loop ends, and the shell is hung up.
    hung_up: AtomicBool,
    /// The session's KILL has gone to the shell's group.
    killed: AtomicBool,
    /// A resume lost output (`Gap`): the client's next resize to the size
    /// the pty has already makes the program redraw.
    redraw: AtomicBool,
}

/// The shell, as the signals the session sends see it.
struct Shell {
    /// Its pid, which is its process group's id, until the shell is
    /// reaped. The loop reaps it only under this lock, so a signal never
    /// goes to a pid given to another process since.
    pid: Option<libc::pid_t>,
    /// The session's TERM has gone: the shell isn't reaped until its KILL
    /// has, so the group's id stays the group's while members left behind
    /// may be alive.
    terminating: bool,
    /// A resumable pty's shell has had its hang-up from the loop.
    hung_up: bool,
}

impl Control {
    /// The shell's pid, until it's reaped.
    pub(crate) fn pid(&self) -> Option<u32> {
        self.shell().pid.and_then(|pid| u32::try_from(pid).ok())
    }

    fn new(poll: Arc<Poller>, pid: u32) -> Control {
        Control {
            poll,
            shell: Mutex::new(Shell {
                pid: libc::pid_t::try_from(pid).ok(),
                terminating: false,
                hung_up: false,
            }),
            hung_up: AtomicBool::new(false),
            killed: AtomicBool::new(false),
            redraw: AtomicBool::new(false),
        }
    }

    fn shell(&self) -> MutexGuard<'_, Shell> {
        self.shell.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `signal` to the shell's process group, unless the shell was reaped
    /// before the session's teardown began: then its group had the
    /// kernel's hang-up, as a local terminal's does when its shell exits.
    fn signal(shell: &Shell, signal: libc::c_int) {
        if let Some(pid) = shell.pid {
            // SAFETY: kill has no memory preconditions. The pid is the
            // shell's, unreaped while the lock is held.
            unsafe {
                libc::kill(-pid, signal);
            }
        }
    }

    /// The session's grace has ended: TERM to the shell's group. From now
    /// on the shell stays unreaped until [`Control::kill`], and the loop
    /// stops: nobody will read its output.
    pub(crate) fn terminate(&self) {
        let mut shell = self.shell();
        shell.terminating = true;
        Self::signal(&shell, libc::SIGTERM);
        drop(shell);
        self.poke();
    }

    /// [`crate::TERM_WAIT`] after the TERM: KILL to the shell's group, the
    /// members its shell left behind included, and the pty is let go of.
    pub(crate) fn kill(&self) {
        let shell = self.shell();
        Self::signal(&shell, libc::SIGKILL);
        drop(shell);
        self.killed.store(true, Ordering::SeqCst);
        self.hang_up();
    }

    /// Ends the loop: the shell is hung up and reaped.
    pub(crate) fn hang_up(&self) {
        self.hung_up.store(true, Ordering::SeqCst);
        self.poke();
    }

    /// Wakes the loop to try again what it waits for: a send held while a
    /// resume's answer stood, say.
    pub(crate) fn poke(&self) {
        let _ = self.poll.notify();
    }

    /// The resume that took the channel up lost output.
    pub(crate) fn owe_redraw(&self) {
        self.redraw.store(true, Ordering::SeqCst);
    }

    fn hung_up(&self) -> bool {
        self.hung_up.load(Ordering::SeqCst)
    }

    /// On its way out: the session has hung it up, or its client is done
    /// with it and the shell has had its hang-up. It stays the session's
    /// until its shell has gone, for the TERM and KILL, but no resume takes
    /// it up again, and its channel may be another pty's on a later link.
    pub(crate) fn leaving(&self) -> bool {
        self.hung_up() || self.shell().hung_up
    }

    fn killed(&self) -> bool {
        self.killed.load(Ordering::SeqCst)
    }

    fn terminating(&self) -> bool {
        self.shell().terminating
    }

    /// Whether the shell may be reaped now, which dropping the pty does:
    /// once the session's TERM has gone, only after its KILL; before it,
    /// once the client is gone (`client_gone`) or the session has let go of
    /// the pty. When it may, no signal goes to its pid from here on. The
    /// look and the letting go are one step, so a TERM can't come between
    /// them.
    fn release(&self, client_gone: bool) -> bool {
        let mut shell = self.shell();
        let go = if shell.terminating {
            self.killed()
        } else {
            client_gone || self.hung_up()
        };
        if go {
            shell.pid = None;
        }
        go
    }

    /// [`Control::release`] for a resumable pty, whose shell a blocking wait
    /// mustn't hide from the session: once the client is gone or the
    /// session has let go of the pty, the shell has its hang-up, and may be
    /// reaped only once it has exited. One that ignores the hang-up stays
    /// the session's to TERM and KILL. Once the TERM has gone, only after
    /// the KILL.
    fn let_shell_go(&self, client_gone: bool) -> bool {
        let mut shell = self.shell();
        let go = if shell.terminating {
            self.killed()
        } else if client_gone || self.hung_up() {
            match shell.pid {
                None => true,
                Some(pid) => {
                    if !shell.hung_up {
                        shell.hung_up = true;
                        // SAFETY: kill has no memory preconditions. The pid
                        // is the shell's, unreaped while the lock is held.
                        unsafe {
                            libc::kill(pid, libc::SIGHUP);
                        }
                    }
                    u32::try_from(pid).is_ok_and(|pid| exited_unreaped(pid).is_some())
                }
            }
        } else {
            false
        };
        if go {
            shell.pid = None;
        }
        go
    }

    /// Asks the pty for its child's news, which reaps the shell once it has
    /// exited, under the lock [`Control::terminate`] and [`Control::kill`]
    /// take; and not at all once the TERM has gone. Only a plain channel's
    /// loop reaps so.
    fn child_event(&self, pty: &mut tty::Pty) -> Option<ChildEvent> {
        let mut shell = self.shell();
        if shell.terminating {
            return None;
        }
        let event = pty.next_child_event();
        if let Some(ChildEvent::Exited(_)) = event {
            shell.pid = None;
        }
        event
    }
}

/// Tells a resumable pty's loop that its shell has exited, without reaping
/// it: a zombie keeps its pid, and so its group's id, from being given to
/// another process, so the session's signals to the group stay safe.
enum ExitWatch {
    /// Readable once the shell has exited.
    #[cfg(target_os = "linux")]
    Pidfd(OwnedFd),
    /// kqueue's exit filter on the shell's pid.
    #[cfg(target_os = "macos")]
    Kqueue(std::num::NonZeroI32),
    /// Nothing can watch (a Linux before 5.3): the loop looks every
    /// [`EXIT_LOOK`].
    Look,
}

impl ExitWatch {
    /// Watches `pid`, the loop's own unreaped child, on `poll`.
    fn start(poll: &Poller, pid: u32) -> ExitWatch {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return ExitWatch::Look;
        };
        match Self::watch(poll, pid) {
            Ok(watch) => watch,
            Err(e) => {
                log!("can't watch shell {pid} for its exit, so the pty looks: {e}");
                ExitWatch::Look
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn watch(poll: &Poller, pid: libc::pid_t) -> io::Result<ExitWatch> {
        use std::os::fd::FromRawFd as _;
        // SAFETY: pidfd_open takes a pid and flags, and returns a new fd.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = libc::c_int::try_from(fd).map_err(io::Error::other)?;
        // SAFETY: the fd is new and this side's alone.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: the fd is deleted from the poller in `stop`, before it's
        // dropped.
        unsafe {
            poll.add_with_mode(&fd, polling::Event::readable(EXIT_TOKEN), PollMode::Oneshot)?;
        }
        Ok(ExitWatch::Pidfd(fd))
    }

    #[cfg(target_os = "macos")]
    fn watch(poll: &Poller, pid: libc::pid_t) -> io::Result<ExitWatch> {
        use polling::os::kqueue::{PollerKqueueExt as _, Process, ProcessOps};
        let pid = std::num::NonZeroI32::new(pid).ok_or_else(|| io::Error::other("pid 0"))?;
        // SAFETY: the pid is this process's child, which stays unreaped
        // until the filter is deleted in `stop`.
        let filter = unsafe { Process::from_pid(pid, ProcessOps::Exit) };
        poll.add_filter(filter, EXIT_TOKEN, PollMode::Oneshot)?;
        Ok(ExitWatch::Kqueue(pid))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn watch(_: &Poller, _: libc::pid_t) -> io::Result<ExitWatch> {
        Ok(ExitWatch::Look)
    }

    /// How often the loop looks, if nothing watches.
    fn look(&self) -> Option<Duration> {
        match self {
            ExitWatch::Look => Some(EXIT_LOOK),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    fn stop(self, poll: &Poller) {
        match self {
            #[cfg(target_os = "linux")]
            ExitWatch::Pidfd(fd) => {
                let _ = poll.delete(&fd);
            }
            #[cfg(target_os = "macos")]
            ExitWatch::Kqueue(pid) => {
                use polling::os::kqueue::{PollerKqueueExt as _, Process, ProcessOps};
                // SAFETY: as in `watch`: the child is still unreaped.
                let filter = unsafe { Process::from_pid(pid, ProcessOps::Exit) };
                let _ = poll.delete_filter(filter);
            }
            ExitWatch::Look => {
                let _ = poll;
            }
        }
    }
}

/// The exit code of `pid`, this process's child, if it has exited (`None`
/// inside for a signal), leaving it unreaped.
fn exited_unreaped(pid: u32) -> Option<Option<i32>> {
    let pid = libc::id_t::try_from(pid).ok()?;
    // SAFETY: an all-zero siginfo_t is a valid value to be written over.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` is a valid siginfo_t for waitid to fill.
    if unsafe { libc::waitid(libc::P_PID, pid, &mut info, flags) } != 0 {
        return None;
    }
    #[cfg(target_os = "linux")]
    // SAFETY: waitid filled a child's siginfo_t, or left it zeroed.
    let (from, status) = unsafe { (info.si_pid(), info.si_status()) };
    #[cfg(not(target_os = "linux"))]
    let (from, status) = (info.si_pid, info.si_status);
    // WNOHANG with the child still running leaves si_pid at 0.
    if from == 0 {
        return None;
    }
    Some((info.si_code == libc::CLD_EXITED).then_some(status))
}

/// A pty's channel: a plain stream, which belongs to the link, or a
/// resumable one, which outlives it.
enum Channel {
    Link(Stream),
    Kept(ResumableStream),
}

impl Channel {
    fn chan(&self) -> u16 {
        match self {
            Channel::Link(stream) => stream.chan(),
            Channel::Kept(stream) => stream.chan(),
        }
    }

    fn send(&self, body: &PtyOut) -> Result<(), MuxError> {
        match self {
            Channel::Link(stream) => stream.send(body),
            Channel::Kept(stream) => stream.send(body),
        }
    }

    fn decode(&self, body: &[u8]) -> Result<PtyIn, FrameError> {
        match self {
            Channel::Link(stream) => stream.decode(body),
            Channel::Kept(stream) => stream.decode(body),
        }
    }

    /// Whether the client has cancelled a resumable channel, which wakes
    /// nothing here: the loop looks.
    fn cancelled(&self) -> bool {
        match self {
            Channel::Link(_) => false,
            // An empty send only asks whether a send may go.
            Channel::Kept(stream) => matches!(
                stream.try_send_bytes(&[]),
                Err(MuxError::Cancelled | MuxError::LinkLost(_))
            ),
        }
    }

    fn end(&self, status: Status) {
        let _ = match self {
            Channel::Link(stream) => stream.end(status),
            Channel::Kept(stream) => stream.end(status),
        };
    }

    /// The client's next body; `None` once it has ended its direction, or
    /// the link (of a plain channel) is lost.
    fn poll_body(&mut self, cx: &mut Context<'_>) -> Poll<Option<Vec<u8>>> {
        match self {
            Channel::Link(stream) => stream.poll_recv(cx).map(|event| match event {
                Some(Event::Data(body)) => Some(body),
                Some(Event::End(_)) | None => None,
            }),
            Channel::Kept(stream) => stream.poll_recv(cx).map(|event| match event {
                Some(StreamEvent::Data(body)) => Some(body),
                // A client never drops what it sends, so it sends no gap.
                Some(StreamEvent::Gap(lost)) => {
                    log!("a pty's client lost {lost} bytes of its input");
                    None
                }
                Some(StreamEvent::End(_)) | None => None,
            }),
        }
    }

    /// Sends `body` if there's the credit now. A resumable channel whose
    /// resume answer stands holds what would pass its cap until the resume
    /// is done, which pokes the loop.
    fn poll_send(&self, body: &PtyOut, cx: &mut Context<'_>) -> Poll<Result<(), ()>> {
        let sent = match self {
            Channel::Link(stream) => pin!(stream.send_async(body)).poll(cx),
            Channel::Kept(stream) => pin!(stream.send_async(body)).poll(cx),
        };
        match sent {
            Poll::Ready(Ok(())) => Poll::Ready(Ok(())),
            Poll::Ready(Err(MuxError::Overflow { .. })) => Poll::Pending,
            // Cancelled, or a plain channel's link is lost.
            Poll::Ready(Err(_)) => Poll::Ready(Err(())),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// What the loop gives back to be let go of, in order.
struct Ended {
    pty: tty::Pty,
    channel: Channel,
    /// The client ended its direction or cancelled, or the session let go
    /// of the pty: nobody will read what it has to say.
    client_gone: bool,
    /// Why the loop couldn't go on, if the poller failed it.
    failed: Option<io::Error>,
}

/// One pty's loop: the pty's bytes to the channel and the channel's to the
/// pty.
struct Pump {
    pty: tty::Pty,
    channel: Channel,
    poll: Arc<Poller>,
    /// A plain channel's: says when the client ends its direction or
    /// cancels, or the link is lost.
    stop: Option<StopSignal>,
    control: Arc<Control>,
    /// The size the pty has now.
    size: PtySize,
    /// Taken off the channel, not yet written to the pty.
    input: Vec<u8>,
    /// A body waiting for the credit to send.
    output: Option<PtyOut>,
    exit: Exit,
    client_gone: bool,
    /// A resumable channel's: what tells the loop the shell has exited.
    watch: Option<ExitWatch>,
    failed: Option<io::Error>,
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
    fn new(
        pty: tty::Pty,
        channel: Channel,
        poll: Arc<Poller>,
        stop: Option<StopSignal>,
        control: Arc<Control>,
        size: PtySize,
    ) -> Pump {
        Pump {
            pty,
            channel,
            poll,
            stop,
            control,
            size,
            input: Vec::new(),
            output: None,
            exit: Exit::Running,
            client_gone: false,
            watch: None,
            failed: None,
        }
    }

    fn run(mut self) -> Ended {
        let waker = Waker::from(Arc::new(Notify(self.poll.clone())));
        let mut cx = Context::from_waker(&waker);
        let mut interest = polling::Event::readable(PTY_READ_WRITE_TOKEN);
        // SAFETY: the pty stays registered only while the loop owns it, and
        // is deregistered before it's handed back.
        let registered = unsafe { self.register(interest) };
        if let Err(e) = registered {
            self.failed = Some(e);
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
                if let Err(e) = self.reregister(interest) {
                    self.failed = Some(e);
                    break;
                }
            }
            events.clear();
            #[cfg(feature = "test-support")]
            let start = crate::testing::injected_pump_poll_failure();
            #[cfg(not(feature = "test-support"))]
            let start: io::Result<()> = Ok(());
            match start.and_then(|()| self.poll.wait(&mut events, self.timeout())) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    self.failed = Some(e);
                    break;
                }
            }
        }
        self.deregister();
        self.ended()
    }

    /// Registers the pty with the poller. A plain channel's goes as
    /// alacritty registers it, with the pipe its SIGCHLD handler writes to,
    /// and the loop reaps the shell when it exits. A resumable one's shell
    /// isn't reaped by the loop: the pty alone goes, and the shell's exit
    /// is watched without reaping it ([`ExitWatch`]).
    ///
    /// # Safety
    ///
    /// The pty must be deregistered before it's dropped.
    unsafe fn register(&mut self, interest: polling::Event) -> io::Result<()> {
        match self.channel {
            // SAFETY: as the caller promises.
            Channel::Link(_) => unsafe { self.pty.register(&self.poll, interest, PollMode::Level) },
            Channel::Kept(_) => {
                // SAFETY: as the caller promises.
                unsafe {
                    (self.poll).add_with_mode(self.pty.file(), interest, PollMode::Level)?;
                }
                self.watch = Some(ExitWatch::start(&self.poll, self.pty.child().id()));
                Ok(())
            }
        }
    }

    fn reregister(&mut self, interest: polling::Event) -> io::Result<()> {
        match self.channel {
            Channel::Link(_) => (self.pty).reregister(&self.poll, interest, PollMode::Level),
            Channel::Kept(_) => {
                (self.poll).modify_with_mode(self.pty.file(), interest, PollMode::Level)
            }
        }
    }

    fn deregister(&mut self) {
        match self.channel {
            Channel::Link(_) => {
                let _ = self.pty.deregister(&self.poll);
            }
            Channel::Kept(_) => {
                let _ = self.poll.delete(self.pty.file());
                if let Some(watch) = self.watch.take() {
                    watch.stop(&self.poll);
                }
            }
        }
    }

    /// How long the loop waits before it looks again for what no event
    /// tells it of: a resumable channel's client that cancels while the
    /// shell's held input keeps the channel unread, or the shell's exit
    /// where nothing watches for it.
    fn timeout(&self) -> Option<Duration> {
        let running = matches!(self.exit, Exit::Running);
        let exit = (self.watch.as_ref()).and_then(|w| w.look().filter(|_| running));
        exit.into_iter().chain(self.cancel_look()).min()
    }

    /// How long the loop waits before it looks again for a cancel no
    /// event tells it of: a resumable channel's client that cancels while
    /// the shell's held input keeps the channel unread.
    fn cancel_look(&self) -> Option<Duration> {
        let unread = self.input.len() >= INPUT_HELD;
        (unread && matches!(self.channel, Channel::Kept(_))).then_some(CANCEL_LOOK)
    }

    fn ended(self) -> Ended {
        Ended {
            pty: self.pty,
            channel: self.channel,
            client_gone: self.client_gone,
            failed: self.failed,
        }
    }

    /// The shell's exit code, once it has exited (`None` inside for a
    /// signal).
    fn exited(&mut self) -> Option<Option<i32>> {
        match self.channel {
            // Asked each time, which also empties the SIGCHLD pipe the
            // poller waits on: once the shell is reaped, its status is kept.
            Channel::Link(_) => match self.control.child_event(&mut self.pty) {
                Some(ChildEvent::Exited(status)) => Some(status.and_then(|s| s.code())),
                _ => None,
            },
            // Left unreaped, holding its group's id until the pty is let go
            // of or the session's KILL.
            Channel::Kept(_) => exited_unreaped(self.pty.child().id()),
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
        if self.stop.as_ref().is_some_and(StopSignal::is_stopped)
            || self.control.hung_up()
            || self.control.terminating()
            || self.channel.cancelled()
        {
            self.client_gone = true;
            return true;
        }
        // Input until the channel has no more, or the pty takes no more: a
        // write that makes room takes more at once, as no waker is set
        // while the hold is full.
        loop {
            let Ok(full) = self.take_input(cx) else {
                self.client_gone = true;
                return true;
            };
            self.write_input();
            if !(full && self.input.len() < INPUT_HELD) {
                break;
            }
        }
        if let Exit::Running = self.exit
            && let Some(code) = self.exited()
        {
            self.exit = Exit::Draining {
                code,
                left: FINAL_READS,
            };
        }
        let Ok(quiet) = self.pump_output(cx) else {
            self.client_gone = true;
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
                self.channel.end(Status::Ok);
                true
            }
            Poll::Ready(Err(())) => {
                self.client_gone = true;
                true
            }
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
            match self.channel.poll_body(cx) {
                Poll::Ready(Some(body)) => match self.channel.decode(&body) {
                    Ok(PtyIn::Input(bytes)) => self.input.extend(bytes),
                    Ok(PtyIn::Resize(size)) => self.resize(size),
                    Err(e) => {
                        log!("a pty's client sent a bad body: {e}");
                        return Err(());
                    }
                },
                // The client ended its direction, or a plain channel's
                // link went.
                Poll::Ready(None) => return Err(()),
                Poll::Pending => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Sizes the pty: the kernel tells the program (`SIGWINCH`) if the size
    /// changed. After a resume that lost output, a resize to the size the
    /// pty has already is the client asking for a redraw: the size goes
    /// one row off and back, so the program hears of it all the same. Only
    /// that resize takes the owed redraw: one that changes the size (a
    /// replay from before the dropped link) sets it and leaves it owed.
    fn resize(&mut self, size: PtySize) {
        let redraw = size == self.size && self.control.redraw.swap(false, Ordering::SeqCst);
        // These fail only for a fd that isn't a pty's.
        if redraw {
            let rows = if size.rows > 1 {
                size.rows - 1
            } else {
                size.rows + 1
            };
            let _ = tcsetwinsize(self.pty.file(), winsize(PtySize { rows, ..size }));
        }
        let _ = tcsetwinsize(self.pty.file(), winsize(size));
        self.size = size;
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
        let sent = self.channel.poll_send(body, cx);
        if let Poll::Ready(Ok(())) = sent {
            self.output = None;
        }
        sent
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
