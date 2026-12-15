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
//! takes it. Dropping the writer ends this direction, the program's EOF.
//! Dropping the reader cancels the other, and the host closes the
//! program's stdout, so its next write fails, as a local one's would.
//!
//! Its exit, its signals and the waits that reap it go on channel 5, as
//! does the release that dropping its exit sends (neither a signal nor the
//! release waits for the host's answer in the caller's thread). Once the
//! host has reaped a program it forgets it, so a lost answer to the request
//! that reaped it can't be asked for again: a wait, a kill or a cancel
//! first hears how the program ended, which reaps nothing, and only then
//! asks for the reaping.
//!
//! The program belongs to its session, and outlives a lost link (D § 3,
//! § 7). Its channels are [`ResumableStream`]s, listed with the ptys' for
//! the reconnect's `Hello.resume` ([`RemoteHost::resume_streams`]), and each
//! takes itself up on the session's next connection from where this side had
//! read, so every byte arrives once, in order; what's written meanwhile is
//! held, up to a window of it, past which writes wait. A read waits through
//! the outage too. Where the host couldn't keep all the output, the gap is
//! told to whoever watches the pipe's link ([`ProcessIo::stdout_link`]), or
//! fails the read if nobody does. A wait that reaps the program is sent
//! again on the next connection, a signal of a [`ProcessKill`] isn't, and a
//! program let go while the link is down is released on the next. Once the
//! session is gone, or no connection is coming, reads, writes and waits fail
//! with
//! [`super::LinkError::Lost`]. Starting a program isn't a read, so it isn't
//! run again on a lost link (D § 7).
//!
//! A debug adapter's relayed TCP connection (`RemoteAdapterLauncher`, D
//! § 5, § 8) is read and written through the same [`Channel`], made by
//! [`Channel::relayed`]: the host's relay holds the connection to the
//! port only while the link it was opened on is up, so that channel isn't
//! listed for a resume, and the link's loss fails its reads and writes.

use super::conn::{Attempt, Conn, Failed, Retry};
use super::fs::{ended, mux_failed, request};
use super::{Listed, RemoteHost, Wakeup, first_event, wire};
use fe_host::{
    ErrPipe, LinkNotice, LinkWatch, Pipe, ProcSpec, ProcessExit, ProcessHost, ProcessIo,
    ProcessKill,
};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{
    CHUNK, ControlOp, Event, Mux, MuxError, OpenTarget, Opened, PathBytes, ProcId, ProcOpen,
    ProcSignal, ProcStarted, ProcStderr, ProcStdio, ProcessData, ProcessOp, ResumableStream,
    ResumeHandle, SessionToken, Status, Stream, StreamEvent, chan,
};
use std::ffi::{OsStr, OsString};
use std::future::Future as _;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(feature = "test-support")]
thread_local! {
    static BEFORE_REAPING: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(feature = "test-support")]
impl RemoteHost {
    /// Runs `run` in the next wait, kill or cancel of a program on this
    /// thread once it has heard how the program ended, before it asks for
    /// the reaping.
    #[doc(hidden)]
    pub fn before_next_reap(run: impl FnOnce() + 'static) {
        BEFORE_REAPING.set(Some(Box::new(run)));
    }
}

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
            resumable: true,
        }));
        let ((main, started, stderr), attempt) =
            (self.conn).run_on(Retry::Never, |attempt| start(attempt, &open))?;
        let ProcStarted { id, pid, .. } = started;
        let session = Session {
            conn: self.conn.clone(),
            token: attempt.connection.welcome().session,
        };
        // A link lost before both channels are listed for a resume leaves
        // the program out of reach: it's let go.
        let listed = Listed::new(&attempt, main.handle()).and_then(|main_listed| {
            let stderr_listed = (stderr.as_ref())
                .map(|stream| Listed::new(&attempt, stream.handle()))
                .transpose()?;
            Ok((main_listed, stderr_listed))
        });
        let (main_listed, stderr_listed) = match listed {
            Ok(listed) => listed,
            Err(e) => {
                session.release(&attempt, id);
                return Err(e);
            }
        };

        let main = Channel::new(main, main_listed, &session, &attempt);
        let stdin = (spec.stdio.stdin == Pipe::Piped)
            .then(|| Box::new(ChildIn(main.clone())) as Box<dyn Write + Send>);
        if stdin.is_none() {
            main.end();
        }
        let stdout = (spec.stdio.stdout == Pipe::Piped).then(|| ChildOut::new(main.clone()));
        // Neither piped: the channel goes now.
        drop(main);
        let stderr = stderr.zip(stderr_listed).map(|(stream, listed)| {
            let channel = Channel::new(stream, listed, &session, &attempt);
            channel.end();
            ChildOut::new(channel)
        });
        let gone = Arc::new(AtomicBool::new(false));
        let mut exited = RemoteExit {
            session: session.clone(),
            id,
            exited: None,
            status: None,
            reaped: None,
            gone: gone.clone(),
        };
        // Asked now, so `try_wait` has an answer as soon as there is one.
        exited.watch(attempt);
        Ok(ProcessIo {
            stdin,
            stdout_link: stdout.as_ref().map(ChildOut::link),
            stderr_link: stderr.as_ref().map(ChildOut::link),
            stdout: stdout.map(|out| Box::new(out) as Box<dyn Read + Send>),
            stderr: stderr.map(|out| Box::new(out) as Box<dyn Read + Send>),
            // Read off the link, not a pipe of this process's.
            stdout_fd: None,
            stderr_fd: None,
            exited: Box::new(exited),
            kill: Arc::new(RemoteKill { session, id, gone }),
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
) -> Result<(ResumableStream, ProcStarted, Option<ResumableStream>), Failed> {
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
    let claim = |chan| {
        mux.resumable(chan, INITIAL_WINDOW as usize)
            .map_err(mux_failed)
    };
    let mut main = claim(chan)?;
    let started = match first_event(mux, &mut main) {
        Some(StreamEvent::Data(body)) => {
            main.decode::<ProcStarted>(&body).map_err(wire::invalid)?
        }
        Some(StreamEvent::End(Status::LinkLost) | StreamEvent::Gap(_)) | None => {
            return Err(Failed::Lost);
        }
        Some(StreamEvent::End(_)) => {
            return Err(wire::invalid("a program's channel that ended before it began").into());
        }
    };
    let stderr = match started.stderr {
        None => None,
        Some(chan) => match claim(chan) {
            Ok(stream) => Some(stream),
            Err(e) => {
                // It has started, and nothing here could reach it.
                let _ = mux.notify(chan::PROCESS, &ProcessOp::Release(started.id));
                return Err(e);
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

/// The session a program belongs to, over the window's [`Conn`].
#[derive(Clone)]
struct Session {
    conn: Conn,
    token: SessionToken,
}

impl Session {
    /// Whether `attempt` is a connection of this session.
    fn holds(&self, attempt: &Attempt) -> bool {
        attempt.connection.welcome().session == self.token
    }

    /// The connection now, if it's one of this session's.
    fn live(&self) -> Option<Attempt> {
        self.conn.live().ok().filter(|a| self.holds(a))
    }

    /// The connection of this session after `attempt`'s, waiting for it:
    /// [`super::LinkError::Lost`] once none is coming.
    fn next(&self, attempt: &Attempt) -> io::Result<Attempt> {
        (self.conn.next(attempt).ok())
            .filter(|next| self.holds(next))
            .ok_or_else(|| attempt.lost())
    }

    /// Releases program `id`: on `attempt`'s link if it's up, without
    /// waiting, and otherwise on the next, from a thread that waits for it.
    fn release(&self, attempt: &Attempt, id: ProcId) {
        let release = ProcessOp::Release(id);
        if attempt.mux().notify(chan::PROCESS, &release).is_ok() {
            return;
        }
        let (session, mut attempt) = (
            self.clone(),
            Attempt {
                generation: attempt.generation,
                connection: attempt.connection.clone(),
            },
        );
        // Should it not start, the program goes when the session ends.
        let _ = thread::Builder::new()
            .name(format!("remote-release-{}", id.0))
            .spawn(move || {
                while let Ok(next) = session.next(&attempt) {
                    if next.mux().notify(chan::PROCESS, &release).is_ok() {
                        return;
                    }
                    attempt = next;
                }
            });
    }
}

/// Where a channel's stream is.
struct On {
    /// The connection it's on, or was last on.
    attempt: Attempt,
    /// How many times a later connection has taken it up.
    resumes: u64,
    /// No connection will: the session is gone, none is coming, or the host
    /// no longer has the channel.
    lost: bool,
}

/// A channel's stream.
enum Carried {
    /// A program's, which follows the session to its next connection.
    Resumable(ResumableStream),
    /// A relayed TCP connection's (D § 8), which stays on the connection it
    /// was opened on: the host drops the relay with the link.
    Relayed(Stream),
}

impl Carried {
    fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<StreamEvent>> {
        match self {
            Carried::Resumable(stream) => stream.poll_recv(cx),
            Carried::Relayed(stream) => stream.poll_recv(cx).map(|event| {
                event.map(|event| match event {
                    Event::Data(bytes) => StreamEvent::Data(bytes),
                    Event::End(status) => StreamEvent::End(status),
                })
            }),
        }
    }

    fn poll_send(&self, bytes: &[u8], cx: &mut Context<'_>) -> Poll<Result<(), MuxError>> {
        match self {
            Carried::Resumable(stream) => pin!(stream.send_bytes_async(bytes)).poll(cx),
            Carried::Relayed(stream) => pin!(stream.send_bytes_async(bytes)).poll(cx),
        }
    }

    fn end(&self, status: Status) {
        let _ = match self {
            Carried::Resumable(stream) => stream.end(status),
            Carried::Relayed(stream) => stream.end(status),
        };
    }

    fn cancel(&self) {
        match self {
            Carried::Resumable(stream) => stream.cancel(),
            Carried::Relayed(stream) => stream.cancel(),
        }
    }
}

/// How a resumable channel follows its session.
struct Resume {
    handle: ResumeHandle,
    session: Session,
    /// Its entry on the list a reconnect sends, until it's dropped.
    listed: Option<Listed>,
    /// What the [`Conn`] tells of its connections, while this is held.
    _follows: Arc<dyn Fn() + Send + Sync>,
}

/// A channel's bytes, both ways, shared by its handles: one of a program's
/// (resumable), or a relayed TCP connection's ([`Channel::relayed`]).
pub(crate) struct Channel {
    /// Taken turns at; nobody waits holding it.
    stream: Mutex<Option<Carried>>,
    /// None for a relayed connection's, which no later connection takes up.
    resume: Option<Resume>,
    on: Mutex<On>,
    /// Wakes a read waiting for the host's bytes.
    reading: Arc<Wakeup>,
    /// Wakes a write waiting for credit, or for the link.
    writing: Arc<Wakeup>,
}

impl Channel {
    fn new(
        stream: ResumableStream,
        listed: Listed,
        session: &Session,
        attempt: &Attempt,
    ) -> Arc<Channel> {
        let channel = Arc::new_cyclic(|channel: &Weak<Channel>| {
            let channel = channel.clone();
            Channel {
                resume: Some(Resume {
                    handle: stream.handle(),
                    session: session.clone(),
                    listed: Some(listed),
                    _follows: Arc::new(move || {
                        if let Some(channel) = channel.upgrade() {
                            channel.follow();
                        }
                    }),
                }),
                stream: Mutex::new(Some(Carried::Resumable(stream))),
                on: Mutex::new(On::at(attempt)),
                reading: Arc::default(),
                writing: Arc::default(),
            }
        });
        if let Some(resume) = &channel.resume {
            session.conn.watch(&resume._follows);
        }
        // A connection put in before it was watched.
        channel.follow();
        channel
    }

    /// A relayed TCP connection's channel, `stream` on `attempt`'s link
    /// (D § 5, § 8): bytes go both ways as they come, and the link's loss
    /// fails the reads and writes with [`super::LinkError::Lost`]. The
    /// connection to the port is the host's, which its relay drops with the
    /// link, so no later connection takes it up.
    pub(crate) fn relayed(stream: Stream, attempt: &Attempt) -> Arc<Channel> {
        Arc::new(Channel {
            stream: Mutex::new(Some(Carried::Relayed(stream))),
            resume: None,
            on: Mutex::new(On::at(attempt)),
            reading: Arc::default(),
            writing: Arc::default(),
        })
    }

    fn on(&self) -> MutexGuard<'_, On> {
        self.on.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn with_stream<T>(&self, call: impl FnOnce(&mut Carried) -> T) -> T {
        let mut stream = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        call(stream.as_mut().expect("held until the channel drops"))
    }

    /// Takes the channel up on the [`Conn`]'s next connection, if it has
    /// one by now, and wakes whoever waits on it.
    fn follow(&self) {
        {
            let mut on = self.on();
            if !on.lost {
                take_up(self.resume.as_ref(), &mut on);
            }
        }
        self.reading.wake_up();
        self.writing.wake_up();
    }

    /// Ends this side's direction: the program's stdin closes.
    fn end(&self) {
        self.with_stream(|stream| stream.end(Status::Ok));
    }

    /// Drops it both ways: asks the host to stop sending and ends this side
    /// `Cancelled`, which on a relayed connection drops the connection at
    /// the host too (fe-remote-proto's `relay`).
    pub(crate) fn close(&self) {
        self.with_stream(|stream| {
            stream.cancel();
            stream.end(Status::Cancelled);
        });
    }

    /// Sends `bytes`, at most a chunk, waiting for credit, or, with more
    /// held than may be while the link is down, for the next.
    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        let waker = Waker::from(self.writing.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            // Nothing more is taken for a channel no connection will have
            // again: the stream would hold it, and it could never arrive.
            {
                let mut on = self.on();
                if !on.lost && on.attempt.mux().lost().is_some() {
                    take_up(self.resume.as_ref(), &mut on);
                }
                if on.lost {
                    return Err(on.attempt.lost());
                }
            }
            let sent = self.with_stream(|stream| stream.poll_send(bytes, &mut cx));
            match sent {
                Poll::Ready(Ok(())) => return Ok(()),
                Poll::Ready(Err(MuxError::Overflow { .. })) | Poll::Pending => {}
                Poll::Ready(Err(MuxError::LinkLost(_))) => return Err(self.on().attempt.lost()),
                // The program has closed its stdin, or exited; or the
                // relayed connection's peer has closed its end.
                Poll::Ready(Err(_)) => return Err(io::ErrorKind::BrokenPipe.into()),
            }
            let on = self.on();
            if on.lost {
                return Err(on.attempt.lost());
            }
            drop(on);
            self.writing.wait(None);
        }
    }
}

impl On {
    fn at(attempt: &Attempt) -> On {
        On {
            attempt: Attempt {
                generation: attempt.generation,
                connection: attempt.connection.clone(),
            },
            resumes: 0,
            lost: false,
        }
    }
}

/// Takes a channel up on the session's connection after `on`'s, if there is
/// one: a resumable one through `resume`. A relayed one is lost with the
/// link it's on.
fn take_up(resume: Option<&Resume>, on: &mut On) {
    match resume {
        Some(resume) => follow(&resume.session, &resume.handle, on),
        None => on.lost |= on.attempt.mux().lost().is_some(),
    }
}

/// Takes `handle`'s stream up on the session's connection after `on`'s, if
/// there is one.
fn follow(session: &Session, handle: &ResumeHandle, on: &mut On) {
    let next = match session.conn.next_unless(&on.attempt, || true) {
        Ok(Some(next)) => next,
        Ok(None) => return,
        // No next connection is coming.
        Err(_) => {
            on.lost = true;
            return;
        }
    };
    let welcome = next.connection.welcome();
    let chan = handle.chan();
    let answer = (welcome.streams.iter()).find(|s| s.chan() == chan);
    let Some(&answer) = answer.filter(|_| session.holds(&next)) else {
        on.lost = true;
        return;
    };
    match next.mux().resume(handle, answer) {
        Ok(()) => on.resumes += 1,
        Err(MuxError::Resume { .. }) => on.lost = true,
        // That link is lost already: the one after resumes it.
        Err(_) => {}
    }
    on.attempt = next;
}

impl Drop for Channel {
    /// The stream ends both ways. With the link down, the host hears of
    /// that, and gets what was written, only from the resumed channel, so a
    /// thread waits to resume it.
    fn drop(&mut self) {
        let on = self.on.get_mut().unwrap_or_else(|e| e.into_inner());
        if !on.lost {
            take_up(self.resume.as_ref(), on);
        }
        let up = on.attempt.mux().lost().is_none();
        drop(
            (self.stream.get_mut())
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
        if up || on.lost {
            return;
        }
        let Some(resume) = self.resume.as_mut() else {
            return;
        };
        let (session, handle, listed) = (
            resume.session.clone(),
            resume.handle.clone(),
            resume.listed.take(),
        );
        let mut on = On::at(&on.attempt);
        // Should it not start, the next resume leaves the channel out, and
        // the host closes the pipes.
        let _ = thread::Builder::new()
            .name(format!("remote-process-{}", handle.chan()))
            .spawn(move || {
                while on.resumes == 0 && !on.lost && session.next(&on.attempt).is_ok() {
                    follow(&session, &handle, &mut on);
                }
                drop(listed);
            });
    }
}

/// A channel's writer: a program's stdin, or a relayed connection's way to
/// the host. Dropped, it ends this side's direction.
pub(crate) struct ChildIn(pub(crate) Arc<Channel>);

impl Write for ChildIn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(CHUNK);
        if n > 0 {
            self.0.send(&buf[..n])?;
        }
        Ok(n)
    }

    /// What's written is on its way, or held for the next link: the mux has
    /// it.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for ChildIn {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// A channel's reader: a program's stdout or stderr, or a relayed
/// connection's way from the host. Dropped, it cancels the host's direction.
pub(crate) struct ChildOut {
    channel: Arc<Channel>,
    /// The host's last bytes, from `at` on not yet read.
    held: Vec<u8>,
    at: usize,
    /// The host's direction has ended.
    done: bool,
    /// Who hears of the link, from `read`.
    watch: Arc<Mutex<Option<LinkWatch>>>,
    /// The link's loss has been told, its return not yet.
    down: bool,
    /// The resumes told.
    resumes: u64,
    /// How much a gap nobody watched for lost: every read fails.
    broken: Option<u64>,
}

impl ChildOut {
    pub(crate) fn new(channel: Arc<Channel>) -> ChildOut {
        ChildOut {
            channel,
            held: Vec::new(),
            at: 0,
            done: false,
            watch: Arc::default(),
            down: false,
            resumes: 0,
            broken: None,
        }
    }

    /// Registers this pipe's watch ([`ProcessIo::stdout_link`]).
    fn link(&self) -> Box<dyn FnOnce(LinkWatch) + Send> {
        let watch = self.watch.clone();
        Box::new(move |told| *watch.lock().unwrap_or_else(|e| e.into_inner()) = Some(told))
    }

    /// Tells the watch `notice`: false if nobody watches.
    fn tell(&self, notice: LinkNotice) -> bool {
        let mut watch = self.watch.lock().unwrap_or_else(|e| e.into_inner());
        watch.as_mut().map(|watch| watch(notice)).is_some()
    }

    /// The host's next bytes, waiting for them, through a lost link: `None`
    /// at the end.
    fn recv(&mut self) -> io::Result<Option<Vec<u8>>> {
        if let Some(lost) = self.broken {
            return Err(gap(lost));
        }
        let waker = Waker::from(self.channel.reading.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            let (up, resumes, lost) = {
                let on = self.channel.on();
                (on.attempt.mux().lost().is_none(), on.resumes, on.lost)
            };
            if resumes > self.resumes {
                if !self.down {
                    self.tell(LinkNotice::Reconnecting);
                }
                self.tell(LinkNotice::Resumed);
                (self.down, self.resumes) = (false, resumes);
            }
            if !up && !self.down {
                self.tell(LinkNotice::Reconnecting);
                self.down = true;
            }
            let event = self.channel.with_stream(|stream| stream.poll_recv(&mut cx));
            match event {
                Poll::Ready(Some(StreamEvent::Data(bytes))) => return Ok(Some(bytes)),
                Poll::Ready(Some(StreamEvent::Gap(lost))) => {
                    if !self.tell(LinkNotice::Gap { lost }) {
                        self.broken = Some(lost);
                        return Err(gap(lost));
                    }
                }
                Poll::Ready(Some(StreamEvent::End(Status::Ok)) | None) => return Ok(None),
                Poll::Ready(Some(StreamEvent::End(status))) => {
                    return match ended(status) {
                        Err(Failed::Io(error)) => Err(error),
                        Ok(()) | Err(Failed::Lost) => Err(self.channel.on().attempt.lost()),
                    };
                }
                Poll::Pending if lost => {
                    self.tell(LinkNotice::Ended);
                    return Err(self.channel.on().attempt.lost());
                }
                Poll::Pending => {
                    let gone = up && {
                        let on = self.channel.on();
                        on.attempt.mux().poll_lost(&mut cx).is_ready()
                    };
                    if !gone {
                        self.channel.reading.wait(None);
                    }
                }
            }
        }
    }
}

/// The error for output with `lost` bytes gone that nobody was told of.
fn gap(lost: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{lost} bytes of output were lost while disconnected"),
    )
}

impl Drop for ChildOut {
    /// The host closes the pipe, whether or not stdin, on the same channel,
    /// is still held.
    fn drop(&mut self) {
        self.channel.with_stream(|stream| stream.cancel());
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
            match self.recv()? {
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

/// The program's exit, which the host reaps when this says.
struct RemoteExit {
    session: Session,
    id: ProcId,
    /// The `Exited` request, answered once the program has exited, and the
    /// connection it went on.
    exited: Option<(Attempt, Stream)>,
    /// How it exited, once the host has said.
    status: Option<ExitStatus>,
    /// How it exited, once it's reaped.
    reaped: Option<ExitStatus>,
    /// Set once it's reaped: [`RemoteKill`] sends nothing then.
    gone: Arc<AtomicBool>,
}

impl RemoteExit {
    /// Asks on `attempt`'s link to hear of the exit.
    fn watch(&mut self, attempt: Attempt) {
        let exited = request(attempt.mux(), chan::PROCESS, &ProcessOp::Exited(self.id)).ok();
        self.exited = exited.map(|stream| (attempt, stream));
    }

    /// The connection to ask on.
    fn attempt(&self) -> io::Result<Attempt> {
        let attempt = self.session.conn.live()?;
        match self.session.holds(&attempt) {
            true => Ok(attempt),
            false => Err(attempt.lost()),
        }
    }

    /// Sends `signal` to the program's group, on the session's next
    /// connection should the link go. A host that no longer knows the
    /// program says so to what asks next.
    fn signal(&self, attempt: &mut Attempt, signal: ProcSignal) -> io::Result<()> {
        let op = ProcessOp::Signal(self.id, signal);
        loop {
            match answer(attempt.mux(), &op) {
                Ok(_) | Err(Failed::Io(_)) => return Ok(()),
                Err(Failed::Lost) => *attempt = self.session.next(attempt)?,
            }
        }
    }

    /// Hears how the program ends, without reaping it, so the answer can be
    /// asked for again: it's kept in `status`. Waits for the session's next
    /// connection should the link go, and no longer than `until`: false if
    /// that passed first. A host that no longer knows the program answers
    /// what asks next.
    fn hear(&mut self, attempt: &mut Attempt, until: Option<Instant>) -> io::Result<bool> {
        if self.status.is_some() {
            return Ok(true);
        }
        let wakeup: Arc<Wakeup> = Arc::default();
        let waker = Waker::from(wakeup.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            let op = ProcessOp::Exited(self.id);
            let mut reply = match request(attempt.mux(), chan::PROCESS, &op) {
                Ok(reply) => reply,
                Err(Failed::Io(error)) => return Err(error),
                Err(Failed::Lost) => {
                    *attempt = self.session.next(attempt)?;
                    continue;
                }
            };
            loop {
                match reply.poll_recv(&mut cx) {
                    Poll::Ready(Some(Event::Data(body))) => {
                        match reply.decode::<ProcessData>(&body).map_err(wire::invalid)? {
                            ProcessData::Status(status) => {
                                self.status = Some(ExitStatus::from_raw(status.0));
                                return Ok(true);
                            }
                            data => {
                                return Err(wire::invalid(format_args!("{data:?} for an exit")));
                            }
                        }
                    }
                    Poll::Ready(Some(Event::End(status))) => match ended(status) {
                        Err(Failed::Lost) => break,
                        _ => return Ok(true),
                    },
                    Poll::Ready(None) => break,
                    Poll::Pending => {
                        let left = until.map(|at| at.saturating_duration_since(Instant::now()));
                        if left.is_some_and(|left| left.is_zero()) {
                            return Ok(false);
                        }
                        wakeup.wait(left);
                    }
                }
            }
            *attempt = self.session.next(attempt)?;
        }
    }

    /// Sends `op`, which reaps the program, once [`Self::hear`] has, and
    /// takes its status, waiting for the session's next connection should
    /// the link go: the request is sent again there.
    fn reap(&mut self, mut attempt: Attempt, op: ProcessOp) -> io::Result<ExitStatus> {
        self.hear(&mut attempt, None)?;
        #[cfg(feature = "test-support")]
        if let Some(run) = BEFORE_REAPING.take() {
            run();
        }
        let status = loop {
            let answered = answer(attempt.mux(), &op).and_then(|data| match data {
                ProcessData::Status(status) => Ok(ExitStatus::from_raw(status.0)),
                data => Err(wire::invalid(format_args!("{data:?} answering {op:?}")).into()),
            });
            match answered {
                Ok(status) => break status,
                // The one before reaped it, and its answer was lost.
                Err(Failed::Io(error)) => match self.status {
                    Some(status) if error.kind() == io::ErrorKind::NotFound => break status,
                    _ => return Err(error),
                },
                Err(Failed::Lost) => attempt = self.session.next(&attempt)?,
            }
        };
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
        // Asked again on each next connection: no answer yet while the link
        // is down.
        let epoch = self.session.conn.epoch();
        if epoch.disconnected
            || (self.exited.as_ref()).is_none_or(|(on, _)| on.generation != epoch.generation)
        {
            let attempt = self.session.conn.live()?;
            if !self.session.holds(&attempt) {
                return Err(attempt.lost());
            }
            self.watch(attempt);
        }
        let Some((_, stream)) = self.exited.as_mut() else {
            return Ok(None);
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
            Poll::Ready(Some(Event::End(Status::LinkLost))) => {
                self.exited = None;
                Ok(None)
            }
            Poll::Ready(Some(Event::End(status))) => Err(match ended(status) {
                Err(Failed::Io(error)) => error,
                Ok(()) | Err(Failed::Lost) => wire::invalid("an exit that never came"),
            }),
            Poll::Ready(None) => Err(wire::invalid("an exit that never came")),
            Poll::Pending => Ok(None),
        }
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.reaped {
            return Ok(status);
        }
        let attempt = self.attempt()?;
        self.reap(attempt, ProcessOp::Wait(self.id))
    }

    fn kill(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.reaped {
            return Ok(status);
        }
        let mut attempt = self.attempt()?;
        // Its end is heard before the reaping is asked for.
        self.signal(&mut attempt, ProcSignal::Kill)?;
        self.reap(attempt, ProcessOp::Kill(self.id))
    }

    fn cancel_within(&mut self, grace: Duration) -> io::Result<ExitStatus> {
        if let Some(status) = self.reaped {
            return Ok(status);
        }
        let mut attempt = self.attempt()?;
        self.signal(&mut attempt, ProcSignal::Terminate)?;
        // A grace past what an `Instant` holds has no end.
        let until = Instant::now().checked_add(grace);
        if !self.hear(&mut attempt, until)? {
            self.signal(&mut attempt, ProcSignal::Kill)?;
        }
        // What the program left running has the rest of the grace.
        let left = until.map_or(grace, |at| at.saturating_duration_since(Instant::now()));
        let grace_ms = u64::try_from(left.as_millis()).unwrap_or(u64::MAX);
        self.reap(
            attempt,
            ProcessOp::Cancel {
                id: self.id,
                grace_ms,
            },
        )
    }
}

impl Drop for RemoteExit {
    /// What's left of the program is killed and reaped on the host, as
    /// dropping a local one's exit does, a round trip later: the release is
    /// queued on the link in this thread, and nothing waits for its answer
    /// (the mux lets that go as it comes), so a drop on the UI thread
    /// awaits no network (D § 11). With the link down, a thread sends it
    /// once the session is resumed; a session that isn't ends its programs.
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
        if self.reaped.is_some() {
            return;
        }
        if let Some(attempt) = self.session.live() {
            self.session.release(&attempt, self.id);
        }
    }
}

/// The program's signals, sent to its group on the host.
///
/// A signal is queued on the link in the caller's thread, so signals go in
/// the order they're sent, and nothing waits for its answer (the mux lets
/// that go as it comes): a notebook's interrupt or the app's quit, on the
/// UI thread, awaits no network (D § 11), and spends no thread. So a signal
/// is true unless the program is known to be reaped (its exit here has
/// reaped it, or let it go) or the link is down, when it isn't held for the
/// next; the host signals nothing once it has reaped the program, as a
/// local handle doesn't.
struct RemoteKill {
    session: Session,
    id: ProcId,
    gone: Arc<AtomicBool>,
}

impl RemoteKill {
    fn signal(&self, signal: ProcSignal) -> bool {
        let op = ProcessOp::Signal(self.id, signal);
        !self.gone.load(Ordering::SeqCst)
            && (self.session.live())
                .is_some_and(|attempt| attempt.mux().notify(chan::PROCESS, &op).is_ok())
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
