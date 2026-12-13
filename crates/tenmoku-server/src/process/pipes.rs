//! A program's pipes spliced to its channel (fe-remote-proto's `process`
//! module has the wire's rules): what it writes to stdout (or stderr) goes
//! out as raw `Data`, held to the channel's credit, so a client that stops
//! reading stops the program's writes in turn; what the client sends is
//! written to its stdin.
//!
//! A thread for each direction, as a relay has (fe-remote-proto's
//! `relay`): they take turns at the stream under its lock, and neither
//! waits while holding it. Each pipe is closed as a local one would be:
//! stdout's at the client's cancel (it let go of its reader), so the
//! program's next write fails; stdin's at the client's `End(Ok)`, which is
//! its EOF. A lost link closes neither: the program belongs to the session
//! (D § 3). On a plain channel its pipes are held open, unread, until it's
//! reaped. A resumable one ([`Channel::Kept`]) goes on as if nothing
//! happened: its output is read on into the stream's resend buffer, which
//! keeps the newest [`super::PROCESS_KEPT`] bytes past what the client has
//! acknowledged, and its input waits for the next link. The session holds
//! its [`Splice`], to wake a send held while a resume's answer stood, and
//! to let the channel go: when the client's resume no longer lists it, or
//! the session ends, both pipes close as at a cancel and an `End`.
//!
//! Output is read only once its pipe has something to read: the thread
//! waits on a `Poller` that the stream's stop signal wakes too, through a
//! watcher of its own (as the pty's loop is woken), so a cancel or a lost
//! link reaches a program that's writing nothing, and its pipe is closed
//! (or held, for a lost link) then, not at its next write. A resumable
//! stream has no stop signal, and its cancel wakes nothing here: the wait
//! looks for it every [`CANCEL_LOOK`], as a resumable pty's loop looks. A
//! host that gives no pipe to wait on (fe-host's `ProcessIo::stdout_fd`) is
//! read as it comes, and the stop is seen at the next write.

use super::table::Proc;
use crate::pty::WATCH_STACK;
use fe_remote_proto::{
    CHUNK, Event, IoError, MuxError, ResumableStream, ResumeHandle, Status, StopSignal, Stream,
    StreamEvent, Wakeup,
};
use polling::{Events, PollMode, Poller};
use serde::Serialize;
use std::future::Future as _;
use std::io::{self, Read, Write};
use std::os::fd::{BorrowedFd, RawFd};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::Duration;

/// How often the wait on a resumable channel's output pipe looks for the
/// client's cancel, which wakes nothing here, or the session letting go.
const CANCEL_LOOK: Duration = Duration::from_millis(100);

/// A program's stdout or stderr: its reader, and the pipe it reads if the
/// host gave one to wait on.
pub(crate) struct PipeOut {
    reader: Box<dyn Read + Send>,
    fd: Option<RawFd>,
}

impl PipeOut {
    /// `fd` must be the pipe `reader` reads, open while it's held.
    pub(crate) fn new(reader: Box<dyn Read + Send>, fd: Option<RawFd>) -> PipeOut {
        PipeOut { reader, fd }
    }
}

/// A program's channel: a plain stream, which belongs to the link, or a
/// resumable one, which belongs to the session.
pub(crate) enum Channel {
    Link(Stream),
    Kept(ResumableStream),
}

/// What the client's direction gives the program's stdin.
enum Input {
    Data(Vec<u8>),
    /// A plain channel's link is lost.
    Lost,
    /// The client's EOF, or it's gone.
    End,
}

impl Channel {
    fn chan(&self) -> u16 {
        match self {
            Channel::Link(stream) => stream.chan(),
            Channel::Kept(stream) => stream.chan(),
        }
    }

    fn send<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        match self {
            Channel::Link(stream) => stream.send(body),
            Channel::Kept(stream) => stream.send(body),
        }
    }

    fn end(&self, status: Status) {
        let _ = match self {
            Channel::Link(stream) => stream.end(status),
            Channel::Kept(stream) => stream.end(status),
        };
    }

    /// Asks the client to stop sending: true if it was asked. A resumable
    /// stream has no such ask: what comes on it is read and dropped.
    fn cancel(&self) -> bool {
        match self {
            Channel::Link(stream) => {
                stream.cancel();
                true
            }
            Channel::Kept(_) => false,
        }
    }

    /// Whether the client has let go of its reader (or a resumable stream
    /// has failed, and never resumes).
    fn cancelled(&self) -> bool {
        match self {
            Channel::Link(stream) => stream.cancelled(),
            // An empty send only asks whether a send may go.
            Channel::Kept(stream) => matches!(
                stream.try_send_bytes(&[]),
                Err(MuxError::Cancelled | MuxError::LinkLost(_))
            ),
        }
    }

    /// A plain channel's: says when the client cancels or the link is lost.
    fn stop_signal(&self) -> Option<StopSignal> {
        match self {
            Channel::Link(stream) => Some(stream.stop_signal()),
            Channel::Kept(_) => None,
        }
    }

    fn poll_send(&self, bytes: &[u8], cx: &mut Context<'_>) -> Poll<Result<(), MuxError>> {
        match self {
            Channel::Link(stream) => pin!(stream.send_bytes_async(bytes)).poll(cx),
            Channel::Kept(stream) => pin!(stream.send_bytes_async(bytes)).poll(cx),
        }
    }

    fn poll_input(&mut self, cx: &mut Context<'_>) -> Poll<Input> {
        match self {
            Channel::Link(stream) => stream.poll_recv(cx).map(|event| match event {
                Some(Event::Data(bytes)) => Input::Data(bytes),
                Some(Event::End(Status::LinkLost)) => Input::Lost,
                Some(Event::End(_)) | None => Input::End,
            }),
            Channel::Kept(stream) => stream.poll_recv(cx).map(|event| match event {
                Some(StreamEvent::Data(bytes)) => Input::Data(bytes),
                // A client never drops what it sends, so it sends no gap.
                Some(StreamEvent::Gap(lost)) => {
                    log!("a program's client lost {lost} bytes of its input");
                    Input::End
                }
                Some(StreamEvent::End(_)) | None => Input::End,
            }),
        }
    }
}

struct Shared {
    chan: u16,
    /// `None` once both directions have ended.
    stream: Mutex<Option<Channel>>,
    /// Wakes the direction that sends, when credit comes.
    sending: Arc<Wakeup>,
    /// Wakes the direction that receives.
    receiving: Arc<Wakeup>,
    /// The directions still running.
    running: AtomicUsize,
    /// The session has let go of a resumable channel.
    let_go: AtomicBool,
}

/// A program's channel and the pipes spliced to it: what the session holds
/// of a resumable one, to wake it or let it go.
#[derive(Clone)]
pub(crate) struct Splice(Arc<Shared>);

impl Splice {
    /// Holds `stream` for the pipes [`Splice::start`] splices to it.
    pub(crate) fn new(stream: Channel) -> Splice {
        Splice(Arc::new(Shared {
            chan: stream.chan(),
            stream: Mutex::new(Some(stream)),
            sending: Arc::default(),
            receiving: Arc::default(),
            running: AtomicUsize::new(0),
            let_go: AtomicBool::new(false),
        }))
    }

    pub(crate) fn chan(&self) -> u16 {
        self.0.chan
    }

    /// Whether `other` is this splice.
    pub(crate) fn is(&self, other: &Splice) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// A resumable channel's handle, for the session's resume.
    pub(crate) fn handle(&self) -> Option<ResumeHandle> {
        match self.0.stream().as_ref() {
            Some(Channel::Kept(stream)) => Some(stream.handle()),
            _ => None,
        }
    }

    /// Sends `body` ahead of the pipes.
    pub(crate) fn send<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        match self.0.stream().as_ref() {
            Some(stream) => stream.send(body),
            None => Err(MuxError::Ended),
        }
    }

    /// Wakes a send to try again: one held while a resume's answer stood.
    pub(crate) fn poke(&self) {
        self.0.sending.wake_up();
    }

    /// The client no longer has the channel, or the session has ended:
    /// the program's output pipe closes as at a cancel, its stdin as at its
    /// end, and the stream goes.
    pub(crate) fn let_go(&self) {
        self.0.let_go.store(true, Ordering::SeqCst);
        self.0.sending.wake_up();
        self.0.receiving.wake_up();
        if self.0.running.load(Ordering::SeqCst) == 0 {
            // Never started, or both directions are done already.
            drop(self.0.stream().take());
        }
    }

    /// Splices `out` (the program's stdout or stderr) to the stream, and
    /// the client's bytes on it to `input` (its stdin). A pipe that isn't
    /// given carries nothing: with no `out`, this side's direction ends at
    /// once.
    pub(crate) fn start(
        &self,
        out: Option<PipeOut>,
        input: Option<Box<dyn Write + Send>>,
        proc: &Arc<Proc>,
    ) {
        let shared = &self.0;
        let chan = shared.chan;
        if out.is_none() {
            shared.end(Status::Ok);
        }
        let directions = usize::from(out.is_some()) + usize::from(input.is_some());
        shared.running.store(directions, Ordering::SeqCst);
        if directions == 0 {
            drop(shared.stream().take());
            return;
        }
        if let Some(out) = out {
            let (up, proc) = (shared.clone(), proc.clone());
            let spawned = thread::Builder::new()
                .name(format!("process-out-{chan}"))
                .spawn(move || {
                    up.pipe_to_channel(out, &proc);
                    up.finish();
                });
            if let Err(e) = spawned {
                // The pipe went with the thread, so the program's writes fail.
                log!("can't relay a program's output on channel {chan}: {e}");
                shared.end(Status::Error(IoError::from(&e)));
                shared.finish();
            }
        }
        if let Some(input) = input {
            let (down, proc) = (shared.clone(), proc.clone());
            let spawned = thread::Builder::new()
                .name(format!("process-in-{chan}"))
                .spawn(move || {
                    down.channel_to_pipe(input, &proc);
                    down.finish();
                });
            if let Err(e) = spawned {
                // Its stdin is closed: what the client sends is refused.
                log!("can't relay a program's input on channel {chan}: {e}");
                shared.cancel();
                shared.finish();
            }
        }
    }
}

impl Shared {
    fn stream(&self) -> MutexGuard<'_, Option<Channel>> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn let_go(&self) -> bool {
        self.let_go.load(Ordering::SeqCst)
    }

    /// One direction has ended. After the last, the stream goes.
    fn finish(&self) {
        if self.running.fetch_sub(1, Ordering::SeqCst) == 1 {
            drop(self.stream().take());
        }
    }

    /// Ends this side's direction, unless it has ended or the link is gone.
    fn end(&self, status: Status) {
        if let Some(stream) = self.stream().as_ref() {
            stream.end(status);
        }
    }

    /// Asks the client to stop sending: the program's stdin is closed.
    /// False where it can't be asked (a resumable stream).
    fn cancel(&self) -> bool {
        self.stream().as_ref().is_some_and(Channel::cancel)
    }

    /// The client has let go of its reader, or the session of the channel.
    fn cancelled(&self) -> bool {
        self.let_go() || self.stream().as_ref().is_some_and(Channel::cancelled)
    }

    fn pipe_to_channel(&self, out: PipeOut, proc: &Proc) {
        let PipeOut { mut reader, fd } = out;
        let relayed = match fd.map(|fd| self.idle(fd)).transpose() {
            Ok(mut idle) => self.relay(&mut reader, idle.as_mut()),
            // As if its thread hadn't started: the pipe goes, so the
            // program's writes fail.
            Err(e) => {
                log!("can't wait on a program's output: {e}");
                Relayed::End(Status::Error(IoError::from(&e)))
            }
        };
        // The wait on the pipe has gone by now, before the pipe can.
        match relayed {
            Relayed::End(status) => self.end(status),
            Relayed::Stopped => self.stopped(reader, proc),
            // Held open for the session, unread: the program blocks once
            // the pipe is full.
            Relayed::Lost => proc.park(Box::new(reader)),
            Relayed::Gone => {}
        }
    }

    /// Sends what `reader` reads until it or the stream ends, reading only
    /// once `idle` (if there's a pipe to wait on) says there's something.
    fn relay(&self, reader: &mut Box<dyn Read + Send>, mut idle: Option<&mut Idle>) -> Relayed {
        let mut buf = vec![0; CHUNK];
        loop {
            if let Some(idle) = idle.as_mut()
                && !idle.readable(|| self.cancelled())
            {
                return Relayed::Stopped;
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => return Relayed::End(Status::Ok),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Relayed::End(Status::Error(IoError::from(&e))),
            };
            match self.send(&buf[..n]) {
                Ok(()) => {}
                // Only a plain stream's link is lost; a resumable stream
                // that fails so never resumes.
                Err(MuxError::LinkLost(_)) => match self.stream().as_ref() {
                    Some(Channel::Link(_)) => return Relayed::Lost,
                    _ => return Relayed::Gone,
                },
                // The client let go of its reader, or the session of the
                // channel: so does this side, and the program's next write
                // fails, as a local one's would.
                Err(MuxError::Cancelled) => return Relayed::End(Status::Cancelled),
                Err(_) => return Relayed::Gone,
            }
        }
    }

    /// The stream must stop: a lost link holds the pipe open for the
    /// session, unread, so the program blocks once it's full; a cancel
    /// (the client let go of its reader) lets it go, and the program's next
    /// write fails, as a local one's would.
    fn stopped(&self, reader: Box<dyn Read + Send>, proc: &Proc) {
        if self.cancelled() {
            drop(reader);
            self.end(Status::Cancelled);
        } else {
            proc.park(Box::new(reader));
        }
    }

    /// Waits on `fd` beside the stream's stop.
    fn idle(&self, fd: RawFd) -> io::Result<Idle> {
        let stop = match self.stream().as_ref() {
            Some(stream) => stream.stop_signal(),
            None => return Err(io::Error::other("the stream has ended")),
        };
        Idle::new(fd, stop)
    }

    /// Sends `bytes`, waiting for credit with the stream's lock let go. A
    /// resumable stream's send that the cap refuses while a resume's answer
    /// stands waits for the session's poke once the resume is done.
    fn send(&self, bytes: &[u8]) -> Result<(), MuxError> {
        let waker = Waker::from(self.sending.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            if self.let_go() {
                return Err(MuxError::Cancelled);
            }
            {
                let guard = self.stream();
                let stream = guard.as_ref().ok_or(MuxError::Ended)?;
                match stream.poll_send(bytes, &mut cx) {
                    Poll::Ready(Err(MuxError::Overflow { .. })) | Poll::Pending => {}
                    Poll::Ready(sent) => return sent,
                }
            }
            self.sending.wait();
        }
    }

    fn channel_to_pipe(&self, input: Box<dyn Write + Send>, proc: &Proc) {
        let waker = Waker::from(self.receiving.clone());
        let mut cx = Context::from_waker(&waker);
        let mut input = Some(input);
        loop {
            if self.let_go() {
                // Stdin closes here.
                return;
            }
            let event = match self.stream().as_mut() {
                Some(stream) => stream.poll_input(&mut cx),
                None => Poll::Ready(Input::End),
            };
            match event {
                Poll::Ready(Input::Data(bytes)) => {
                    if let Some(pipe) = input.as_mut()
                        && pipe.write_all(&bytes).is_err()
                    {
                        // The program has closed its stdin, or exited.
                        input = None;
                        if self.cancel() {
                            return;
                        }
                    }
                }
                Poll::Ready(Input::Lost) => {
                    if let Some(pipe) = input {
                        proc.park(Box::new(pipe));
                    }
                    return;
                }
                // The client's EOF, or it's gone: stdin closes here.
                Poll::Ready(Input::End) => return,
                Poll::Pending => self.receiving.wait(),
            }
        }
    }
}

/// How a program's output stopped being sent.
enum Relayed {
    /// This side's direction ends so.
    End(Status),
    /// The stream must stop, which the wait on the pipe saw.
    Stopped,
    /// A send found the link lost.
    Lost,
    /// The stream can't be used.
    Gone,
}

/// Waits for a pipe to have something to read, or for its stream to stop.
struct Idle {
    poll: Arc<Poller>,
    fd: RawFd,
    /// A plain stream's; a resumable one's stop is looked for.
    stop: Option<StopSignal>,
    events: Events,
}

impl Idle {
    /// `fd` stays open, as its reader is held, until this is dropped.
    fn new(fd: RawFd, stop: Option<StopSignal>) -> io::Result<Idle> {
        let poll = Arc::new(Poller::new()?);
        // SAFETY: `fd` is the pipe its reader holds open, and it's taken out
        // again when this drops, before the reader can be.
        let source = unsafe { BorrowedFd::borrow_raw(fd) };
        // SAFETY: as above, deleted before it's closed.
        unsafe { poll.add_with_mode(&source, polling::Event::readable(0), PollMode::Level)? };
        let idle = Idle {
            poll: poll.clone(),
            fd,
            stop: stop.clone(),
            events: Events::new(),
        };
        // A cancel or a lost link wakes the wait, as the pty's is woken.
        if let Some(stop) = stop {
            thread::Builder::new()
                .name(format!("process-out-stop-{fd}"))
                .stack_size(WATCH_STACK)
                .spawn(move || {
                    if stop.wait() {
                        let _ = poll.notify();
                    }
                })?;
        }
        Ok(idle)
    }

    /// True once the pipe can be read (or has closed, or failed: the read
    /// says which); false once the stream must stop, or `cancelled`.
    fn readable(&mut self, cancelled: impl Fn() -> bool) -> bool {
        // A resumable stream's stop wakes nothing: it's looked for.
        let look = self.stop.is_none().then_some(CANCEL_LOOK);
        loop {
            if self.stop.as_ref().is_some_and(StopSignal::is_stopped) || cancelled() {
                return false;
            }
            self.events.clear();
            match self.poll.wait(&mut self.events, look) {
                Ok(_) if self.events.is_empty() => {}
                Ok(_) => return true,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                // Read as it comes, then.
                Err(_) => return true,
            }
        }
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        // The watcher goes.
        if let Some(stop) = &self.stop {
            stop.release();
        }
        // SAFETY: the pipe is still open: its reader outlives this.
        let _ = self.poll.delete(unsafe { BorrowedFd::borrow_raw(self.fd) });
    }
}
