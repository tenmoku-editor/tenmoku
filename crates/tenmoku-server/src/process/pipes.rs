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
//! (D § 3), so its pipes are held open, unread, until it's reaped.
//!
//! Output is read only once its pipe has something to read: the thread
//! waits on a `Poller` that the stream's stop signal wakes too, through a
//! watcher of its own (as the pty's loop is woken), so a cancel or a lost
//! link reaches a program that's writing nothing, and its pipe is closed
//! (or held, for a lost link) then, not at its next write. A host that
//! gives no pipe to wait on (fe-host's `ProcessIo::stdout_fd`) is read as
//! it comes, and the stop is seen at the next write.

use super::table::Proc;
use crate::pty::WATCH_STACK;
use fe_remote_proto::{CHUNK, Event, IoError, MuxError, Status, StopSignal, Stream, Wakeup};
use polling::{Events, PollMode, Poller};
use std::future::Future as _;
use std::io::{self, Read, Write};
use std::os::fd::{BorrowedFd, RawFd};
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;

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

struct Shared {
    /// `None` once both directions have ended.
    stream: Mutex<Option<Stream>>,
    /// Wakes the direction that sends, when credit comes.
    sending: Arc<Wakeup>,
    /// Wakes the direction that receives.
    receiving: Arc<Wakeup>,
    /// The directions still running.
    running: AtomicUsize,
}

/// Splices `out` (the program's stdout or stderr) to `stream`, and the
/// client's bytes on it to `input` (its stdin). A pipe that isn't given
/// carries nothing: with no `out`, this side's direction ends at once.
pub(crate) fn splice(
    stream: Stream,
    out: Option<PipeOut>,
    input: Option<Box<dyn Write + Send>>,
    proc: &Arc<Proc>,
) {
    let chan = stream.chan();
    if out.is_none() {
        let _ = stream.end(Status::Ok);
    }
    let directions = usize::from(out.is_some()) + usize::from(input.is_some());
    let shared = Arc::new(Shared {
        stream: Mutex::new(Some(stream)),
        sending: Arc::default(),
        receiving: Arc::default(),
        running: AtomicUsize::new(directions),
    });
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

impl Shared {
    fn stream(&self) -> MutexGuard<'_, Option<Stream>> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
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
            let _ = stream.end(status);
        }
    }

    /// Asks the client to stop sending: the program's stdin is closed.
    fn cancel(&self) {
        if let Some(stream) = self.stream().as_ref() {
            stream.cancel();
        }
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
                && !idle.readable()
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
                Err(MuxError::LinkLost(_)) => return Relayed::Lost,
                // The client let go of its reader: so does this side, and
                // the program's next write fails, as a local one's would.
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
        let cancelled = self.stream().as_ref().is_some_and(Stream::cancelled);
        if cancelled {
            drop(reader);
            self.end(Status::Cancelled);
        } else {
            proc.park(Box::new(reader));
        }
    }

    /// Waits on `fd` beside the stream's stop.
    fn idle(&self, fd: RawFd) -> io::Result<Idle> {
        let stop = (self.stream().as_ref())
            .map(Stream::stop_signal)
            .ok_or_else(|| io::Error::other("the stream has ended"))?;
        Idle::new(fd, stop)
    }

    /// Sends `bytes`, waiting for credit with the stream's lock let go.
    fn send(&self, bytes: &[u8]) -> Result<(), MuxError> {
        let waker = Waker::from(self.sending.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            {
                let guard = self.stream();
                let stream = guard.as_ref().ok_or(MuxError::Ended)?;
                let sent = pin!(stream.send_bytes_async(bytes));
                if let Poll::Ready(r) = sent.poll(&mut cx) {
                    return r;
                }
            }
            self.sending.wait();
        }
    }

    fn channel_to_pipe(&self, mut input: Box<dyn Write + Send>, proc: &Proc) {
        let waker = Waker::from(self.receiving.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            let event = match self.stream().as_mut() {
                Some(stream) => stream.poll_recv(&mut cx),
                None => Poll::Ready(None),
            };
            match event {
                Poll::Ready(Some(Event::Data(bytes))) => {
                    if input.write_all(&bytes).is_err() {
                        // The program has closed its stdin, or exited.
                        return self.cancel();
                    }
                }
                Poll::Ready(Some(Event::End(Status::LinkLost))) => {
                    return proc.park(Box::new(input));
                }
                // The client's EOF, or it's gone: stdin closes here.
                Poll::Ready(Some(Event::End(_)) | None) => return,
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
    stop: StopSignal,
    events: Events,
}

impl Idle {
    /// `fd` stays open, as its reader is held, until this is dropped.
    fn new(fd: RawFd, stop: StopSignal) -> io::Result<Idle> {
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
        thread::Builder::new()
            .name(format!("process-out-stop-{fd}"))
            .stack_size(WATCH_STACK)
            .spawn(move || {
                if stop.wait() {
                    let _ = poll.notify();
                }
            })?;
        Ok(idle)
    }

    /// True once the pipe can be read (or has closed, or failed: the read
    /// says which); false once the stream must stop.
    fn readable(&mut self) -> bool {
        loop {
            if self.stop.is_stopped() {
                return false;
            }
            self.events.clear();
            match self.poll.wait(&mut self.events, None) {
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
        self.stop.release();
        // SAFETY: the pipe is still open: its reader outlives this.
        let _ = self.poll.delete(unsafe { BorrowedFd::borrow_raw(self.fd) });
    }
}
