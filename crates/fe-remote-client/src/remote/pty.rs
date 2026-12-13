//! [`PtyHost`] over `Open{Pty}` (D § 5): the host's tenmoku-server starts
//! the shell on a pty of its own, and the pty's channel feeds one end of a
//! socketpair. The terminal gets the other end as a [`PtyStream`], which
//! fe-terminal drives on the loop a local pty runs on, so nothing past the
//! socket knows the pty is remote. Keystrokes go as they're typed and echo
//! one round trip later: v1 predicts no echo (D § 11).
//!
//! Three threads serve a pty, none waiting on another:
//!
//! - The channel's, which alone holds the stream: it takes the host's
//!   bodies off the channel, hands their output on, and sends the input
//!   and the resizes. It stops receiving while the output it handed on
//!   waits to be written, which holds the host to the channel's window.
//! - One that writes the output to the socket, in order, tells
//!   [`PtyControl::watch_link`]'s closure of the link between the writes,
//!   and closes the exit socket once it has written the last of it
//!   (fe-host's rule: all the output before the exit).
//! - One that reads the terminal's input from the socket.
//!
//! The open isn't run again on a lost link, since starting a shell isn't
//! a read (D § 7), but the pty outlives the link: its channel is a
//! [`ResumableStream`], so the host keeps the shell and its output for the
//! session's grace, and this side keeps what's typed, up to a window. The
//! channel's thread keeps the terminal's socket, waits for the [`Conn`]'s
//! next connection, and takes the channel up on it from where it had read,
//! so every byte arrives once, in order. That needs the reconnect's
//! `Hello.resume` to list the channel ([`RemoteHost::resume_streams`]):
//! the host hangs up a pty it doesn't find there. A pty whose session is
//! gone, or that no connection is coming for, ends with no exit status.

use super::RemoteHost;
use super::conn::{Attempt, Conn, Failed, Retry, STOP_POLL};
use super::fs::{ended, mux_failed, request};
use super::{Wakeup, wire};
use fe_host::{LinkNotice, LinkWatch, PtyControl, PtyEnds, PtyHost, PtyIo, PtySize, PtyStream};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{
    ControlOp, Event, Mux, MuxError, OpenTarget, Opened, PTY_BYTES, PtyIn, PtyOpen, PtyOut,
    ResumableStream, ResumeHandle, SessionToken, Status, StreamEvent, StreamOffset, chan,
};
#[cfg(feature = "test-support")]
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::future::Future as _;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;

/// The output bodies handed on and not yet written to the socket, past
/// which the channel isn't read.
const OUTPUT_HELD: usize = 8;
/// The terminal's input reads waiting to be sent.
const INPUT_HELD: usize = 4;

/// The ptys a reconnect may resume, by their session.
static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

struct Kept {
    id: u64,
    session: SessionToken,
    handle: ResumeHandle,
}

/// A pty's entry in [`KEPT`], there while this is.
struct Listed(u64);

impl Listed {
    /// Lists the pty just opened on `attempt`'s link, unless that link is
    /// lost. A redial asks for the list only once the link is lost, and
    /// both look under the list's lock: so a pty listed here is on every
    /// redial's list, and one a redial may have left out, for the host to
    /// hang up, fails its open instead.
    fn new(attempt: &Attempt, handle: ResumeHandle) -> io::Result<Listed> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut kept = lock(&KEPT);
        if attempt.mux().lost().is_some() {
            return Err(attempt.lost());
        }
        kept.push(Kept {
            id,
            session: attempt.connection.welcome().session,
            handle,
        });
        Ok(Listed(id))
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        lock(&KEPT).retain(|kept| kept.id != self.0);
    }
}

#[cfg(feature = "test-support")]
thread_local! {
    static BEFORE_LISTING: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

impl RemoteHost {
    /// Has this thread's next pty open run `run` once its shell has
    /// started, before the pty is listed for a resume.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn before_next_pty_is_listed(run: impl FnOnce() + 'static) {
        BEFORE_LISTING.set(Some(Box::new(run)));
    }

    /// The `Hello.resume` streams for a reconnect of this host's session:
    /// each of its ptys and where this side has read to. Ask right before
    /// each attempt to connect; the ptys then take themselves up on the
    /// connection [`Conn::reconnected`] puts in. A pty left out of the list
    /// is hung up by the host.
    pub fn resume_streams(&self) -> Vec<StreamOffset> {
        let Some(connection) = self.conn.current() else {
            return Vec::new();
        };
        let session = connection.welcome().session;
        (lock(&KEPT).iter())
            .filter(|kept| kept.session == session)
            .map(|kept| kept.handle.offset())
            .collect()
    }
}

impl PtyHost for RemoteHost {
    fn open(
        &self,
        shell: Option<(String, Vec<String>)>,
        cwd: &Path,
        env: HashMap<String, String>,
        size: PtySize,
    ) -> io::Result<PtyIo> {
        let mut env: Vec<(String, String)> = env.into_iter().collect();
        env.sort();
        let open = ControlOp::Open(OpenTarget::Pty(PtyOpen {
            shell,
            cwd: wire::bytes(cwd),
            env,
            size: wire::pty_size(size),
            resumable: true,
        }));
        let ((stream, pid), attempt) = self
            .conn
            .run_on(Retry::Never, |attempt| started(attempt.mux(), &open))?;
        let chan = stream.chan();
        #[cfg(feature = "test-support")]
        if let Some(run) = BEFORE_LISTING.take() {
            run();
        }
        let listed = Listed::new(&attempt, stream.handle())?;
        let session = attempt.connection.welcome().session;
        let (io, far_io) = UnixStream::pair()?;
        let (exited, far_exited) = UnixStream::pair()?;
        let shared = Arc::new(Shared::default());
        let (output, output_rx) = mpsc::sync_channel(OUTPUT_HELD);
        let (input_tx, input) = mpsc::sync_channel(INPUT_HELD);

        let writing = Writer {
            io: far_io.try_clone()?,
            exited: far_exited,
            output: output_rx,
            shared: shared.clone(),
        };
        let reading = Reader {
            io: far_io,
            input: input_tx,
            wake: shared.wake.clone(),
        };
        let channel = Channel {
            conn: self.conn.clone(),
            attempt,
            session,
            listed,
            stream,
            shared: shared.clone(),
            input,
            size,
            up: true,
            held: VecDeque::new(),
        };
        // The channel's thread goes last: until it starts, the stream
        // drops with this call's failure, which hangs the shell up.
        spawn(format!("remote-pty-out-{chan}"), move || writing.run())?;
        spawn(format!("remote-pty-in-{chan}"), move || reading.run())?;
        spawn(format!("remote-pty-{chan}"), move || channel.run(output))?;
        Ok(PtyIo {
            pid,
            ends: PtyEnds::Stream(PtyStream {
                io,
                exited,
                control: Box::new(Control(shared)),
            }),
        })
    }
}

fn spawn(name: String, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().name(name).spawn(run).map(drop)
}

/// Sends `open` and waits for the channel it makes and the shell's pid,
/// its first body.
fn started(mux: &Mux, open: &ControlOp) -> Result<(ResumableStream, u32), Failed> {
    let mut reply = request(mux, chan::CONTROL, open)?;
    let mut opened = None;
    loop {
        match reply.recv() {
            Some(Event::Data(body)) => {
                opened = Some(reply.decode::<Opened>(&body).map_err(wire::invalid)?);
            }
            Some(Event::End(status)) => break ended(status)?,
            None => return Err(Failed::Lost),
        }
    }
    let Opened { chan } = opened.ok_or_else(|| wire::invalid("an Open that named no channel"))?;
    let mut stream = mux
        .resumable(chan, INITIAL_WINDOW as usize)
        .map_err(mux_failed)?;
    // A lost link doesn't end a resumable stream, and a shell that hasn't
    // said its pid fails the open with it.
    let wake = Arc::new(Wakeup::default());
    let waker = Waker::from(wake.clone());
    let mut cx = Context::from_waker(&waker);
    let first = loop {
        match stream.poll_recv(&mut cx) {
            Poll::Ready(event) => break event,
            Poll::Pending if mux.poll_lost(&mut cx).is_ready() => return Err(Failed::Lost),
            Poll::Pending => wake.wait(None),
        }
    };
    match first {
        Some(StreamEvent::Data(body)) => match stream.decode::<PtyOut>(&body) {
            Ok(PtyOut::Started { pid }) => Ok((stream, pid)),
            Ok(body) => Err(wire::invalid(format_args!("a pty that began with {body:?}")).into()),
            Err(e) => Err(wire::invalid(e).into()),
        },
        Some(StreamEvent::End(Status::Ok)) => {
            Err(wire::invalid("a pty that ended before it began").into())
        }
        Some(StreamEvent::End(status)) => Err(ended(status).err().unwrap_or(Failed::Lost)),
        Some(StreamEvent::Gap(_)) | None => Err(Failed::Lost),
    }
}

/// What the terminal's [`Control`] and the channel's thread share.
#[derive(Default)]
struct Shared {
    /// The channel's thread's: woken by the stream, by the other two
    /// threads as they make room or bring input, and by the control.
    /// Stopped once the terminal drops the pty.
    wake: Arc<Wakeup>,
    /// The latest size not yet sent.
    resize: Mutex<Option<PtySize>>,
    /// How the shell exited, once the host has said.
    status: Mutex<Option<ExitStatus>>,
    /// Who hears of the link.
    watch: Mutex<Option<LinkWatch>>,
    /// Signalled as `watch` is registered, or the pty hung up.
    watched: Condvar,
    /// Who hears of the link at once, from the channel's thread.
    now: Mutex<Now>,
}

/// What [`PtyControl::watch_link_now`]'s watcher is told.
#[derive(Default)]
struct Now {
    watch: Option<LinkWatch>,
    /// The latest notice, for a watch registered after it.
    latest: Option<LinkNotice>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The terminal's side of the pty: resizes, the exit's status, the
/// hang-up, the link's notices.
struct Control(Arc<Shared>);

impl PtyControl for Control {
    fn resize(&mut self, size: PtySize) {
        *lock(&self.0.resize) = Some(size);
        self.0.wake.wake_up();
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        *lock(&self.0.status)
    }

    fn kill(&mut self) {
        // The channel's thread drops the stream, which ends this side and
        // cancels the host's: the host hangs the shell up, unless it has
        // exited already and the channel is done.
        self.0.wake.stop();
        // Under the lock, so a writer about to wait sees the stop.
        let _watch = lock(&self.0.watch);
        self.0.watched.notify_all();
    }

    fn watch_link(&mut self, watch: LinkWatch) {
        *lock(&self.0.watch) = Some(watch);
        self.0.watched.notify_all();
    }

    fn watch_link_now(&mut self, mut watch: LinkWatch) {
        let mut now = lock(&self.0.now);
        // What it missed: that the link was lost, even if it's back, and
        // where it got to.
        if let Some(latest) = now.latest {
            watch(LinkNotice::Reconnecting);
            if latest != LinkNotice::Reconnecting {
                watch(latest);
            }
        }
        now.watch = Some(watch);
    }
}

/// What the channel's thread hands the writer, in order.
enum Out {
    Bytes(Vec<u8>),
    Notice(LinkNotice),
}

/// Why the channel's thread stops.
enum Stop {
    /// The shell exited, or the terminal has gone.
    Done,
    /// The pty is lost, its exit unknown.
    Ended,
}

/// The channel's thread.
struct Channel {
    conn: Conn,
    /// The connection the stream is on, or was last on.
    attempt: Attempt,
    session: SessionToken,
    listed: Listed,
    stream: ResumableStream,
    shared: Arc<Shared>,
    input: Receiver<Vec<u8>>,
    /// The terminal's latest size, to ask for a redraw with.
    size: PtySize,
    /// `attempt`'s link carries the stream.
    up: bool,
    /// What the writer has had no room for.
    held: VecDeque<Out>,
}

impl Channel {
    fn run(mut self, output: SyncSender<Out>) {
        let wake = self.shared.wake.clone();
        let waker = Waker::from(wake.clone());
        let mut cx = Context::from_waker(&waker);
        // A body waiting for the credit, or the link's return, to send.
        let mut sending = None;
        let mut sendable = true;
        let mut reading = true;
        let stop = loop {
            if wake.stopped() {
                break Stop::Done;
            }
            if let Some(stop) = self.follow(&mut cx) {
                break stop;
            }
            if let Some(stop) = self.receive(&mut cx, &output) {
                break stop;
            }
            if sendable {
                sendable = self.send(&mut cx, &mut sending, &mut reading);
            }
            // Nothing tells of the next connection while this one is down.
            wake.wait((!self.up).then_some(STOP_POLL));
        };
        if matches!(stop, Stop::Ended) {
            self.tell_now(LinkNotice::Ended);
            self.held.push_back(Out::Notice(LinkNotice::Ended));
        }
        // A terminal that hung the pty up may not be reading, and waits
        // for nothing. Otherwise the rest goes, however long it takes.
        for out in self.held.drain(..) {
            if wake.stopped() || output.send(out).is_err() {
                break;
            }
        }
        // The writer closes the exit socket once it has written the rest.
        drop(output);
        if matches!(stop, Stop::Done) {
            self.hang_up_later(&mut cx);
        }
        // Dropping the stream ends the pty here and at the host.
        drop(self.listed);
    }

    /// Sees the link go and the next connection come. `Some` once the pty
    /// is lost with it.
    fn follow(&mut self, cx: &mut Context<'_>) -> Option<Stop> {
        if self.up && self.attempt.mux().poll_lost(cx).is_ready() {
            self.went_down();
        }
        match self.conn.next_unless(&self.attempt, || true) {
            Ok(None) => None,
            Ok(Some(next)) => {
                if self.up {
                    self.went_down();
                }
                self.take_up(next)
            }
            // No next connection is coming.
            Err(_) => Some(Stop::Ended),
        }
    }

    fn tell_now(&self, notice: LinkNotice) {
        let mut now = lock(&self.shared.now);
        now.latest = Some(notice);
        if let Some(watch) = now.watch.as_mut() {
            watch(notice);
        }
    }

    fn went_down(&mut self) {
        self.up = false;
        self.tell_now(LinkNotice::Reconnecting);
        self.held.push_back(Out::Notice(LinkNotice::Reconnecting));
    }

    /// Takes the channel up on `next`, as its `Welcome` says. `Some` when
    /// it can't be: the session is fresh, or the host no longer has the
    /// pty.
    fn take_up(&mut self, next: Attempt) -> Option<Stop> {
        let welcome = next.connection.welcome();
        if welcome.session != self.session {
            return Some(Stop::Ended);
        }
        let chan = self.stream.chan();
        let Some(&answer) = welcome.streams.iter().find(|s| s.chan() == chan) else {
            return Some(Stop::Ended);
        };
        match next.mux().resume(&self.stream.handle(), answer) {
            Ok(()) => {
                self.up = true;
                self.tell_now(LinkNotice::Resumed);
                self.held.push_back(Out::Notice(LinkNotice::Resumed));
            }
            Err(MuxError::Resume { .. }) => return Some(Stop::Ended),
            // That link is lost already: the one after resumes it.
            Err(_) => {}
        }
        self.attempt = next;
        None
    }

    /// The terminal has let the pty go, or the shell has exited, while the
    /// link is down: the host hears of it only from the resumed channel,
    /// so this waits for one.
    fn hang_up_later(&mut self, cx: &mut Context<'_>) {
        if self.up && self.attempt.mux().poll_lost(cx).is_ready() {
            self.up = false;
        }
        while !self.up {
            let Ok(next) = self.conn.next(&self.attempt) else {
                return;
            };
            if self.take_up(next).is_some() {
                return;
            }
        }
    }

    /// Hands the writer what's held, then takes the host's bodies while it
    /// has room for them. `Some` once the host's side is done: the shell
    /// has exited or the pty is lost, or the terminal has gone.
    fn receive(&mut self, cx: &mut Context<'_>, output: &SyncSender<Out>) -> Option<Stop> {
        loop {
            while let Some(out) = self.held.pop_front() {
                match output.try_send(out) {
                    Ok(()) => {}
                    Err(TrySendError::Full(out)) => {
                        self.held.push_front(out);
                        return None;
                    }
                    // The terminal has closed its end.
                    Err(TrySendError::Disconnected(_)) => return Some(Stop::Done),
                }
            }
            match self.stream.poll_recv(cx) {
                Poll::Ready(Some(StreamEvent::Data(body))) => {
                    match self.stream.decode::<PtyOut>(&body) {
                        Ok(PtyOut::Output(bytes)) => self.held.push_back(Out::Bytes(bytes)),
                        Ok(PtyOut::Exited(code)) => {
                            let status = code.map(|code| ExitStatus::from_raw((code & 0xff) << 8));
                            *lock(&self.shared.status) = status;
                            return Some(Stop::Done);
                        }
                        // Nothing a host of this build sends.
                        Ok(PtyOut::Started { .. }) | Err(_) => return Some(Stop::Ended),
                    }
                }
                Poll::Ready(Some(StreamEvent::Gap(lost))) => {
                    self.held.push_back(Out::Notice(LinkNotice::Gap { lost }));
                    // The host answers a resize to the size the pty has
                    // with a `SIGWINCH`, so the program redraws (D § 7).
                    lock(&self.shared.resize).get_or_insert(self.size);
                }
                // Ended before the exit (a host that failed): the exit
                // isn't known.
                Poll::Ready(Some(StreamEvent::End(_)) | None) => return Some(Stop::Ended),
                Poll::Pending => return None,
            }
        }
    }

    /// Sends the latest resize, then the input, while the credit lasts, or,
    /// with the link down, while there's room to hold them. False once
    /// nothing more can be sent.
    fn send(
        &mut self,
        cx: &mut Context<'_>,
        sending: &mut Option<PtyIn>,
        reading: &mut bool,
    ) -> bool {
        loop {
            if sending.is_none()
                && let Some(size) = lock(&self.shared.resize).take()
            {
                self.size = size;
                *sending = Some(PtyIn::Resize(wire::pty_size(size)));
            }
            if sending.is_none() && *reading {
                match self.input.try_recv() {
                    Ok(bytes) => *sending = Some(PtyIn::Input(bytes)),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => *reading = false,
                }
            }
            let Some(body) = sending.as_ref() else {
                return true;
            };
            let sent = pin!(self.stream.send_async(body)).poll(cx);
            match sent {
                Poll::Ready(Ok(())) => *sending = None,
                // As much is held as may be: it goes once resumed.
                Poll::Ready(Err(MuxError::Overflow { .. })) | Poll::Pending => return true,
                // The host has hung up: what it sent before is still
                // received.
                Poll::Ready(Err(_)) => return false,
            }
        }
    }
}

/// Writes the host's output to the socket, in order, and tells of the link
/// between the writes. Once the channel's thread lets go of the queue, the
/// last of it has been written, and the exit socket closes: the terminal
/// then reads the exit.
struct Writer {
    io: UnixStream,
    exited: UnixStream,
    output: Receiver<Out>,
    shared: Arc<Shared>,
}

impl Writer {
    fn run(mut self) {
        while let Ok(out) = self.output.recv() {
            self.shared.wake.wake_up();
            match out {
                Out::Bytes(bytes) => {
                    if self.io.write_all(&bytes).is_err() {
                        // The terminal has closed its end.
                        break;
                    }
                }
                Out::Notice(notice) => self.tell(notice),
            }
        }
        drop(self.exited);
    }

    fn tell(&self, notice: LinkNotice) {
        // A watch is registered just after the open, which the link may not
        // wait for: the notice does, and the output after it.
        let shared = &self.shared;
        let mut registered = (shared.watched)
            .wait_while(lock(&shared.watch), |watch| {
                watch.is_none() && !shared.wake.stopped()
            })
            .unwrap_or_else(|e| e.into_inner());
        // Called with no lock held, so it may wait on the terminal.
        let watch = registered.take();
        drop(registered);
        if let Some(mut watch) = watch {
            watch(notice);
            lock(&self.shared.watch).get_or_insert(watch);
        }
    }
}

/// Reads the terminal's input off the socket, for the channel's thread to
/// send.
struct Reader {
    io: UnixStream,
    input: SyncSender<Vec<u8>>,
    wake: Arc<Wakeup>,
}

impl Reader {
    fn run(mut self) {
        let mut buf = vec![0; PTY_BYTES];
        loop {
            let n = match self.io.read(&mut buf) {
                // The terminal has closed its end.
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            if self.input.send(buf[..n].to_vec()).is_err() {
                return;
            }
            self.wake.wake_up();
        }
    }
}
