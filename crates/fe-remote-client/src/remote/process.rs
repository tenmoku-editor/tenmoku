//! [`ProcessHost`] over `Open{Process}` and channel 5 (D § 5): the host's
//! tenmoku-server starts the program in the session, and a remote window's
//! runs, tests, test lenses, formatters and notebook kernels read and
//! write it as they would a local one (fe-remote-proto's `process` module
//! has the wire's rules).
//!
//! The program's stdin and stdout share its channel, and its stderr, piped
//! apart, has one of its own. The handles read and write the channel's
//! stream in the caller's thread, taking turns at it under a lock that
//! neither holds while it waits, so no thread is spent on a pipe: a read
//! waits for the host's bytes, and a write for the channel's credit, which
//! holds a program that floods to the channel's window as the reader
//! takes it. Dropping the reader cancels the host's direction, which
//! closes the program's stdout there; dropping the writer ends this
//! direction, the program's EOF.
//!
//! Its exit, its signals and the waits that reap it go on channel 5, as
//! does the release that dropping its exit sends (neither a signal nor the
//! release waits for the host's answer in the caller's thread), and
//! only on the connection that started it: a program belongs to its
//! session, which a later connection doesn't reach (no session resumes
//! until phase 9, T1991), so they fail with [`super::LinkError::Lost`]
//! once that link is gone. Starting a program isn't a read, so it isn't
//! run again on a lost link (D § 7).

use super::RemoteHost;
use super::Wakeup;
use super::conn::{Attempt, Failed, Retry};
use super::fs::{ended, mux_failed, request};
use super::wire;
use fe_host::{ErrPipe, Pipe, ProcSpec, ProcessExit, ProcessHost, ProcessIo, ProcessKill};
use fe_remote_proto::{
    CHUNK, ControlOp, Event, Mux, MuxError, OpenTarget, Opened, PathBytes, ProcId, ProcOpen,
    ProcSignal, ProcStarted, ProcStderr, ProcStdio, ProcessData, ProcessOp, Status, Stream, chan,
};
use std::ffi::{OsStr, OsString};
use std::future::Future as _;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

impl ProcessHost for RemoteHost {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        let open = ControlOp::Open(OpenTarget::Process(ProcOpen {
            program: PathBytes::from(spec.program.as_os_str()),
            args: (spec.args.iter())
                .map(|arg| PathBytes::from(arg.as_os_str()))
                .collect(),
            env: (spec.env.iter())
                .map(|(name, value)| {
                    (
                        PathBytes::from(name.as_os_str()),
                        PathBytes::from(value.as_os_str()),
                    )
                })
                .collect(),
            cwd: wire::bytes(&spec.cwd),
            stdio: ProcStdio {
                stdin: spec.stdio.stdin == Pipe::Piped,
                stdout: spec.stdio.stdout == Pipe::Piped,
                stderr: match spec.stdio.stderr {
                    ErrPipe::Null => ProcStderr::Null,
                    ErrPipe::Piped => ProcStderr::Piped,
                    ErrPipe::Stdout => ProcStderr::Stdout,
                },
            },
            // The channels belong to the link until this side resumes
            // them (T2337).
            resumable: false,
        }));
        let ((main, started, stderr), attempt) =
            (self.conn).run_on(Retry::Never, |attempt| start(attempt, &open))?;
        let attempt = Arc::new(attempt);
        let ProcStarted { id, pid, .. } = started;

        let main = Arc::new(Channel::new(main, &attempt));
        let stdin = (spec.stdio.stdin == Pipe::Piped)
            .then(|| Box::new(ChildIn(main.clone())) as Box<dyn Write + Send>);
        if stdin.is_none() {
            main.end();
        }
        let stdout = (spec.stdio.stdout == Pipe::Piped)
            .then(|| Box::new(ChildOut::new(main.clone())) as Box<dyn Read + Send>);
        // Neither piped: the channel goes now.
        drop(main);
        let stderr = stderr.map(|stream| {
            let channel = Arc::new(Channel::new(stream, &attempt));
            channel.end();
            Box::new(ChildOut::new(channel)) as Box<dyn Read + Send>
        });
        // Without it, the exit can still be waited for; only `try_wait`
        // can't tell.
        let exited = request(attempt.mux(), chan::PROCESS, &ProcessOp::Exited(id)).ok();
        let gone = Arc::new(AtomicBool::new(false));
        Ok(ProcessIo {
            stdin,
            stdout,
            stderr,
            // Read off the link, not a pipe of this process's.
            stdout_fd: None,
            stderr_fd: None,
            exited: Box::new(RemoteExit {
                attempt: attempt.clone(),
                id,
                exited,
                status: None,
                reaped: None,
                gone: gone.clone(),
            }),
            kill: Arc::new(RemoteKill { attempt, id, gone }),
            pid,
        })
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        let op = ProcessOp::Which(PathBytes::from(program));
        let found = self.conn.run(Retry::Once, |mux| path_reply(mux, &op));
        found.ok().flatten().map(PathBuf::from)
    }

    fn login_path(&self) -> Option<OsString> {
        if let Some(path) = self.login_path.get() {
            return path.clone();
        }
        // The host's login shell doesn't change: its answer is kept, but
        // not a failure to get it.
        let path = (self.conn)
            .run(Retry::Once, |mux| path_reply(mux, &ProcessOp::LoginPath))
            .ok()?;
        self.login_path.get_or_init(|| path).clone()
    }
}

/// Sends `open` and waits for the program's channel, its first body, and
/// its stderr's channel if that's piped apart.
fn start(
    attempt: &Attempt,
    open: &ControlOp,
) -> Result<(Stream, ProcStarted, Option<Stream>), Failed> {
    let mux = attempt.mux();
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
    let mut main = mux.stream(chan).map_err(mux_failed)?;
    let started = match main.recv() {
        Some(Event::Data(body)) => main.decode::<ProcStarted>(&body).map_err(wire::invalid)?,
        Some(Event::End(Status::LinkLost)) | None => return Err(Failed::Lost),
        Some(Event::End(_)) => {
            return Err(wire::invalid("a program's channel that ended before it began").into());
        }
    };
    let stderr = match started.stderr {
        None => None,
        Some(chan) => match mux.stream(chan) {
            Ok(stream) => Some(stream),
            Err(e) => {
                // It has started, and nothing here could reach it.
                let _ = mux.notify(chan::PROCESS, &ProcessOp::Release(started.id));
                return Err(mux_failed(e));
            }
        },
    };
    Ok((main, started, stderr))
}

/// Sends `op` and takes its `Path` answer.
fn path_reply(mux: &Mux, op: &ProcessOp) -> Result<Option<OsString>, Failed> {
    match answer(mux, op)? {
        ProcessData::Path(path) => Ok(path.as_ref().map(wire::name)),
        data => Err(wire::invalid(format_args!("{data:?} answering {op:?}")).into()),
    }
}

/// Sends `op` on channel 5 and takes its one body.
fn answer(mux: &Mux, op: &ProcessOp) -> Result<ProcessData, Failed> {
    let mut reply = request(mux, chan::PROCESS, op)?;
    let mut data = None;
    loop {
        match reply.recv() {
            Some(Event::Data(body)) => {
                data = Some(reply.decode::<ProcessData>(&body).map_err(wire::invalid)?);
            }
            Some(Event::End(status)) => break ended(status)?,
            None => return Err(Failed::Lost),
        }
    }
    Ok(data.ok_or_else(|| wire::invalid(format_args!("no answer to {op:?}")))?)
}

/// Runs `call` on the connection the program started on: a lost link
/// fails it with [`super::LinkError::Lost`].
fn on<T>(attempt: &Attempt, call: impl FnOnce(&Mux) -> Result<T, Failed>) -> io::Result<T> {
    call(attempt.mux()).map_err(|failed| match failed {
        Failed::Io(error) => error,
        Failed::Lost => attempt.lost(),
    })
}

/// One of the program's channels, shared by its handles.
struct Channel {
    /// Taken turns at; nobody waits holding it.
    stream: Mutex<Stream>,
    attempt: Arc<Attempt>,
    /// Wakes a read waiting for the host's bytes.
    reading: Arc<Wakeup>,
    /// Wakes a write waiting for credit.
    writing: Arc<Wakeup>,
}

impl Channel {
    fn new(stream: Stream, attempt: &Arc<Attempt>) -> Channel {
        Channel {
            stream: Mutex::new(stream),
            attempt: attempt.clone(),
            reading: Arc::default(),
            writing: Arc::default(),
        }
    }

    fn stream(&self) -> MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends this side's direction: the program's stdin closes.
    fn end(&self) {
        let _ = self.stream().end(Status::Ok);
    }

    /// The host's next bytes, waiting for them: `None` at the end.
    fn recv(&self) -> io::Result<Option<Vec<u8>>> {
        let waker = Waker::from(self.reading.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            let event = self.stream().poll_recv(&mut cx);
            match event {
                Poll::Ready(Some(Event::Data(bytes))) => return Ok(Some(bytes)),
                Poll::Ready(Some(Event::End(Status::Ok)) | None) => return Ok(None),
                Poll::Ready(Some(Event::End(Status::LinkLost))) => return Err(self.attempt.lost()),
                Poll::Ready(Some(Event::End(status))) => {
                    return match ended(status) {
                        Err(Failed::Io(error)) => Err(error),
                        Ok(()) | Err(Failed::Lost) => Err(self.attempt.lost()),
                    };
                }
                Poll::Pending => self.reading.wait(None),
            }
        }
    }

    /// Sends `bytes`, at most a chunk, waiting for credit.
    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        let waker = Waker::from(self.writing.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            {
                let stream = self.stream();
                let sent = pin!(stream.send_bytes_async(bytes));
                match sent.poll(&mut cx) {
                    Poll::Ready(Ok(())) => return Ok(()),
                    Poll::Ready(Err(MuxError::LinkLost(_))) => return Err(self.attempt.lost()),
                    // The program has closed its stdin, or exited.
                    Poll::Ready(Err(_)) => return Err(io::ErrorKind::BrokenPipe.into()),
                    Poll::Pending => {}
                }
            }
            self.writing.wait(None);
        }
    }
}

/// The program's stdin.
struct ChildIn(Arc<Channel>);

impl Write for ChildIn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(CHUNK);
        if n > 0 {
            self.0.send(&buf[..n])?;
        }
        Ok(n)
    }

    /// What's written is on its way: the mux has it.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for ChildIn {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// The program's stdout or stderr.
struct ChildOut {
    channel: Arc<Channel>,
    /// The host's last bytes, from `at` on not yet read.
    held: Vec<u8>,
    at: usize,
    /// The host's direction has ended.
    done: bool,
}

impl ChildOut {
    fn new(channel: Arc<Channel>) -> ChildOut {
        ChildOut {
            channel,
            held: Vec::new(),
            at: 0,
            done: false,
        }
    }
}

impl Read for ChildOut {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.at == self.held.len() {
            if self.done {
                return Ok(0);
            }
            match self.channel.recv()? {
                Some(bytes) => (self.held, self.at) = (bytes, 0),
                None => self.done = true,
            }
        }
        let n = buf.len().min(self.held.len() - self.at);
        buf[..n].copy_from_slice(&self.held[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Drop for ChildOut {
    /// The host closes the pipe, and the program's next write to it fails,
    /// as a local one's would.
    fn drop(&mut self) {
        self.channel.stream().cancel();
    }
}

/// The program's exit, which the host reaps when this says.
struct RemoteExit {
    attempt: Arc<Attempt>,
    id: ProcId,
    /// The `Exited` request, answered once the program has exited.
    exited: Option<Stream>,
    /// How it exited, once the host has said.
    status: Option<ExitStatus>,
    /// How it exited, once it's reaped.
    reaped: Option<ExitStatus>,
    /// Set once it's reaped: [`RemoteKill`] sends nothing then.
    gone: Arc<AtomicBool>,
}

impl RemoteExit {
    /// Sends `op`, which reaps the program, and takes its status.
    fn reap(&mut self, op: ProcessOp) -> io::Result<ExitStatus> {
        if let Some(status) = self.reaped {
            return Ok(status);
        }
        let status = on(&self.attempt, |mux| match answer(mux, &op)? {
            ProcessData::Status(status) => Ok(ExitStatus::from_raw(status.0)),
            data => Err(wire::invalid(format_args!("{data:?} answering {op:?}")).into()),
        })?;
        self.reaped = Some(status);
        self.gone.store(true, Ordering::SeqCst);
        // Answered already, or never to be.
        self.exited = None;
        Ok(status)
    }
}

impl ProcessExit for RemoteExit {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.reaped.or(self.status) {
            return Ok(Some(status));
        }
        let Some(stream) = self.exited.as_mut() else {
            return Err(io::Error::other("this program's exit isn't watched"));
        };
        let mut cx = Context::from_waker(Waker::noop());
        match stream.poll_recv(&mut cx) {
            Poll::Ready(Some(Event::Data(body))) => match stream.decode::<ProcessData>(&body) {
                Ok(ProcessData::Status(status)) => {
                    let status = ExitStatus::from_raw(status.0);
                    self.status = Some(status);
                    Ok(Some(status))
                }
                Ok(data) => Err(wire::invalid(format_args!("{data:?} for an exit"))),
                Err(e) => Err(wire::invalid(e)),
            },
            Poll::Ready(Some(Event::End(Status::LinkLost))) => Err(self.attempt.lost()),
            Poll::Ready(Some(Event::End(status))) => Err(match ended(status) {
                Err(Failed::Io(error)) => error,
                Ok(()) | Err(Failed::Lost) => wire::invalid("an exit that never came"),
            }),
            Poll::Ready(None) => Err(wire::invalid("an exit that never came")),
            Poll::Pending => Ok(None),
        }
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        self.reap(ProcessOp::Wait(self.id))
    }

    fn kill(&mut self) -> io::Result<ExitStatus> {
        self.reap(ProcessOp::Kill(self.id))
    }

    fn cancel_within(&mut self, grace: Duration) -> io::Result<ExitStatus> {
        let grace_ms = u64::try_from(grace.as_millis()).unwrap_or(u64::MAX);
        self.reap(ProcessOp::Cancel {
            id: self.id,
            grace_ms,
        })
    }
}

impl Drop for RemoteExit {
    /// What's left of the program is killed and reaped on the host, as
    /// dropping a local one's exit does, a round trip later: the release is
    /// queued on the link in this thread, and nothing waits for its answer
    /// (the mux lets that go as it comes), so a drop on the UI thread
    /// awaits no network (D § 11), and spends no thread. With the link
    /// gone, the program is reaped when the session ends.
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
        if self.reaped.is_some() {
            return;
        }
        let release = ProcessOp::Release(self.id);
        let _ = self.attempt.mux().notify(chan::PROCESS, &release);
    }
}

/// The program's signals, sent to its group on the host.
///
/// A signal is queued on the link in the caller's thread, so signals go in
/// the order they're sent, and nothing waits for its answer (the mux lets
/// that go as it comes): a notebook's interrupt or the app's quit, on the
/// UI thread, awaits no network (D § 11), and spends no thread. So a signal
/// is true unless the program is known to be reaped (its exit here has
/// reaped it, or let it go) or the link is gone; the host signals nothing
/// once it has reaped the program, as a local handle doesn't.
struct RemoteKill {
    attempt: Arc<Attempt>,
    id: ProcId,
    gone: Arc<AtomicBool>,
}

impl RemoteKill {
    fn signal(&self, signal: ProcSignal) -> bool {
        !self.gone.load(Ordering::SeqCst)
            && (self.attempt.mux())
                .notify(chan::PROCESS, &ProcessOp::Signal(self.id, signal))
                .is_ok()
    }
}

impl ProcessKill for RemoteKill {
    fn terminate(&self) -> bool {
        self.signal(ProcSignal::Terminate)
    }

    fn kill(&self) -> bool {
        self.signal(ProcSignal::Kill)
    }

    fn interrupt(&self) -> bool {
        self.signal(ProcSignal::Interrupt)
    }
}
