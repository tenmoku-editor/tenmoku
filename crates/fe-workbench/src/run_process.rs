//! Running a program for a run in the workbench's [`Runs`]: a test or build
//! whose output a parser reads as it arrives. A task in a terminal tab
//! ([`crate::task_run`]) is a pty, which gives colour and prompts; this gives
//! plain lines, through pipes.
//!
//! [`RunProcess::start`] starts the program (its argv, folder and
//! environment) only in a trusted folder, on a thread of its own, through
//! the window's [`ProcessHost`], as a process tree of its own (locally
//! kiln-core's `ProcessTree`: a process group on Unix, a job object on
//! Windows) with stdin closed and stdout and stderr piped, or both written
//! to one pipe when [`RunSpec::merged`], so their lines keep the order they
//! were written in.
//! Its lines go to a [`LineSink`] there, off the main thread, in batches of
//! at most one per [`BATCH_INTERVAL`]; what the sink makes of them
//! ([`RunUpdate`]s) is applied to the run once a batch. A line longer than
//! [`MAX_LINE`] comes as several, each but the last a
//! [`LineSink::fragment`]. Once the program has exited and its output is
//! read, the sink's [`LineSink::end`] has its say, before the run ends.
//! Both streams' lines are kept, interleaved as they were read, for the
//! Output view: up to [`OUTPUT_CAP`], past which the oldest go and
//! [`RunOutput::truncated`] is set.
//!
//! A remote host's program runs on through a lost link, and its run with it
//! (D § 7). Where the host couldn't keep all it wrote meanwhile, a line in
//! its stream's place says how many bytes were lost, and a line cut short by
//! the gap ends there. Should the host's session end instead, the run fails.
//!
//! Nothing waits unbounded: the readers hand over a few lines at a time, a
//! batch takes in at most [`BATCH_CAP`], and a few batches wait for the main
//! thread. Past that the pipes fill and the program waits, so a slow sink or
//! main thread slows the program rather than piling up its output.
//!
//! The program's exit finishes its run: zero passed, anything else failed
//! with its code (none if a signal ended it). [`RunProcess::cancel`], or
//! dropping the [`RunProcess`], cancels the run at once and stops the tree:
//! `SIGTERM`, then `SIGKILL` [`GRACE`] later (on Windows the job is
//! terminated at once). A thread that does only that, started before the
//! program is, sends both, so neither waits for the sink or the main thread;
//! with no such thread, nothing starts. A sink that panics stops the program
//! the same way, its run failed. Quitting the app sends every tree still
//! running `SIGTERM`. A program that exits by itself has what it left in its
//! tree killed as it's reaped.
//!
//! The program isn't reaped before its tree is last signalled, and its
//! [`ProcessKill`] signals nothing after that, so on Unix the group's id
//! can't pass to another process meanwhile.

use std::{
    collections::VecDeque,
    ffi::OsStr,
    ffi::OsString,
    io::{BufRead, BufReader, Read},
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use fe_host::{ErrPipe, LoginShell, Pipe, ProcSpec, ProcStdio, ProcessHost, ProcessKill};
#[cfg(unix)]
use fe_host::{LinkNotice, LinkWatch};
use gpui::{App, AppContext as _, Context, Entity, Subscription, Task, WeakEntity};
use kiln_l10n::{tr, verbatim};

use crate::{
    runs::{RunEnd, RunId, RunKind, RunSummary, Runs},
    task_run,
};

/// The least time between two batches of lines handed to a [`LineSink`].
pub const BATCH_INTERVAL: Duration = Duration::from_millis(16);

/// How much output a run keeps, counting each line's bytes and its newline.
pub const OUTPUT_CAP: usize = 8 * 1024 * 1024;

/// How long a cancelled run's tree has between `SIGTERM` and `SIGKILL`.
pub const GRACE: Duration = Duration::from_secs(2);

/// The longest line read as one: a longer one comes as several.
pub const MAX_LINE: usize = 64 * 1024;

/// How much a batch takes in, each line counted as for [`OUTPUT_CAP`], before
/// the runner's thread stops reading until it's handed over: the pipes then
/// fill, and the program waits for the sink and the main thread. A batch may
/// pass it by one line.
pub const BATCH_CAP: usize = 512 * 1024;

/// How many lines the pipe readers may have read that the runner's thread
/// hasn't taken: past that they wait, and so does the program.
const LINES_IN_FLIGHT: usize = 64;

/// How often the runner's thread looks for a cancel and the program's exit.
const POLL: Duration = Duration::from_millis(5);

/// How many batches may wait for the main thread before the runner's thread
/// waits for it, and so the program for the runner. It looks for a cancel
/// as it waits.
const BATCHES_IN_FLIGHT: usize = 8;

/// Which pipe a line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// What a [`LineSink`] says of its run.
#[derive(Clone, Debug, PartialEq)]
pub enum RunUpdate {
    /// How far along it is, from 0 to 1, if that's known.
    Progress(Option<f32>),
    /// What it's done so far.
    Summary(RunSummary),
}

/// What reads a run's lines: a test or build parser. It's called on the
/// runner's thread, never the main one.
pub trait LineSink: Send + 'static {
    /// One line from `stream`, with no line ending, read `at` this long
    /// after the program started. Bytes that aren't UTF-8 are replaced.
    fn line(&mut self, stream: Stream, text: &str, at: Duration) -> Vec<RunUpdate>;

    /// A part of a line longer than [`MAX_LINE`], the rest of which follows,
    /// as [`line`](Self::line) gives it: the line's last part comes to
    /// [`line`](Self::line). Unless a sink says otherwise, each part is a
    /// line of its own.
    fn fragment(&mut self, stream: Stream, text: &str, at: Duration) -> Vec<RunUpdate> {
        self.line(stream, text, at)
    }

    /// The end of a batch: every line read so far has been handed over.
    fn batch_end(&mut self) -> Vec<RunUpdate> {
        Vec::new()
    }

    /// The program has exited and all its output has been handed over: what
    /// the sink still has to say, before the run ends. Not called for a run
    /// that's cancelled, or whose program never started.
    fn end(&mut self) -> Vec<RunUpdate> {
        Vec::new()
    }
}

/// What to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSpec {
    pub kind: RunKind,
    /// The run's title, as [`Runs`] lists it.
    pub title: String,
    /// The program, looked up on the `PATH` it's given if it's a bare name.
    pub program: OsString,
    pub args: Vec<OsString>,
    /// Where it runs, which has to be trusted.
    pub cwd: PathBuf,
    /// Set over the workbench's own environment, with the login shell's
    /// `PATH` unless this has one.
    pub env: Vec<(OsString, OsString)>,
    /// Whether stdout and stderr are one pipe, read in the order the program
    /// wrote them, every line as [`Stream::Stdout`]: for a parser that reads
    /// the two together, as `cargo test`'s does. Else they're read apart, and
    /// two lines from different streams can come in either order.
    pub merged: bool,
}

/// Why [`RunProcess::start`] started nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The folder isn't trusted, or couldn't be resolved to say: with what
    /// running a task there says ([`task_run::untrusted_message`]).
    Untrusted(String),
}

impl Refused {
    /// What to tell the user.
    pub fn message(&self) -> &str {
        match self {
            Self::Untrusted(message) => message,
        }
    }
}

/// One line of a run's output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputLine {
    pub stream: Stream,
    pub text: String,
    /// How long after the program started it was read.
    pub at: Duration,
    /// Whether the line ended here: false for a part of a line longer than
    /// [`MAX_LINE`], whose next part follows.
    pub ends: bool,
}

impl OutputLine {
    /// What it counts for against [`OUTPUT_CAP`]: its bytes and a newline.
    fn size(&self) -> usize {
        self.text.len() + 1
    }
}

/// The output a run keeps: both streams' lines in the order they were read,
/// the newest [`OUTPUT_CAP`] of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunOutput {
    lines: VecDeque<OutputLine>,
    size: usize,
    truncated: bool,
}

impl RunOutput {
    /// The lines kept, oldest first.
    pub fn lines(&self) -> impl ExactSizeIterator<Item = &OutputLine> {
        self.lines.iter()
    }

    /// Whether older lines were dropped to keep under [`OUTPUT_CAP`].
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The size of the lines kept, each with a newline.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Adds `batch`'s lines, which follow these: if it dropped some of its
    /// own to fit the cap, these are older still, so they all go too.
    pub(crate) fn append(&mut self, batch: RunOutput) {
        if batch.truncated {
            *self = batch;
        } else {
            self.extend(batch.lines);
        }
    }

    /// Adds `lines`, dropping the oldest past [`OUTPUT_CAP`].
    pub(crate) fn extend(&mut self, lines: impl IntoIterator<Item = OutputLine>) {
        for line in lines {
            self.size += line.size();
            self.lines.push_back(line);
        }
        while self.size > OUTPUT_CAP {
            let Some(oldest) = self.lines.pop_front() else {
                break;
            };
            self.size -= oldest.size();
            self.truncated = true;
        }
    }
}

/// What the runner's thread tells the main thread.
enum Message {
    /// A batch's lines, those past the cap already dropped, and what the
    /// sink said of them.
    Batch {
        lines: RunOutput,
        updates: Vec<RunUpdate>,
    },
    /// The program couldn't start: why, as a line of output.
    CantRun(String),
    /// The run is over.
    Ended { end: RunEnd, code: Option<i32> },
}

/// Where a run's program is, as the main thread, the runner's thread and
/// the stopper's thread see it.
#[derive(Default)]
struct State {
    /// The tree's signals, while its program isn't reaped.
    tree: Option<Arc<dyn ProcessKill>>,
    /// The program ended by itself, and was reaped, or never started: there's
    /// nothing to stop.
    finished: bool,
    /// The stopper is done: the tree has had its `SIGKILL`, and its program
    /// may be reaped.
    killed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Nothing starts once this is set, and what's started is stopped. Not
    /// in [`State`], whose lock the runner holds while the program starts,
    /// which can stall: the main thread cancels without waiting for it.
    cancelled: AtomicBool,
    changed: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        (self.changed.wait(state)).unwrap_or_else(|poison| poison.into_inner())
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Stops the program, or keeps it from starting. Never waits for the
    /// lock: the stopper's thread, which does, wakes within [`POLL`] at
    /// worst, as a notify may come between its look and its wait.
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.changed.notify_all();
    }

    /// There's nothing to stop.
    fn finish(&self) {
        self.state().finished = true;
        self.changed.notify_all();
    }

    /// As the app quits: `SIGTERM` now, as the stopper's thread may not get
    /// the chance, and nothing starts after this. If the program is
    /// starting, and so the lock is held, the stopper's thread signals it
    /// once it has: the main thread doesn't wait.
    fn quit(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(state) = self.state.try_lock()
            && let Some(tree) = &state.tree
        {
            // Not reaped while it's here and the lock is held.
            tree.terminate();
        }
        self.changed.notify_all();
    }
}

/// The stopper's thread: once the run is cancelled, `SIGTERM` to the tree,
/// and `SIGKILL` [`GRACE`] later, whatever the other threads are doing.
fn stop_when_cancelled(shared: &Shared) {
    let mut state = shared.state();
    while !shared.cancelled() && !state.finished {
        state = (shared.changed.wait_timeout(state, POLL))
            .map_or_else(|poison| poison.into_inner().0, |(state, _)| state);
    }
    if !state.finished
        && let Some(tree) = &state.tree
    {
        // The program isn't reaped until `killed` is set, below.
        tree.terminate();
        let deadline = Instant::now() + GRACE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = (shared.changed.wait_timeout(state, left))
                .map_or_else(|poison| poison.into_inner().0, |(state, _)| state);
        }
        if let Some(tree) = &state.tree {
            tree.kill();
        }
    }
    state.killed = true;
    drop(state);
    shared.changed.notify_all();
}

/// Starts a thread named `name` doing `work`. A test can make it fail.
fn spawn_thread(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    #[cfg(test)]
    if THREADS_LEFT.with(|left| left.replace(left.get().map(|left| left.saturating_sub(1))))
        == Some(0)
    {
        return Err(std::io::ErrorKind::OutOfMemory.into());
    }
    #[cfg(test)]
    let work = {
        // The threads it starts count against the same budget.
        let left = THREADS_LEFT.with(|left| left.get());
        move || {
            THREADS_LEFT.with(|cell| cell.set(left));
            work()
        }
    };
    thread::Builder::new().name(name.into()).spawn(work)?;
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// How many more threads [`spawn_thread`] may start on this thread
    /// before it fails: any number if `None`.
    pub(crate) static THREADS_LEFT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// A program running for a run, and the output it's kept.
pub struct RunProcess {
    run: RunId,
    runs: WeakEntity<Runs>,
    output: RunOutput,
    progress: Option<f32>,
    summary: RunSummary,
    /// Whether the sink gave a summary, which the exit then keeps.
    summarised: bool,
    end: Option<RunEnd>,
    shared: Arc<Shared>,
    _messages: Task<()>,
    /// Its stop as the app quits, and its run's end once it's released.
    _hooks: [Subscription; 2],
}

impl RunProcess {
    /// Starts `spec` on `host`, the window's ([`fe_host::HostSet::process`]),
    /// for a new run in `runs`, its lines to `sink`, if its folder resolves
    /// to one that's trusted when it's checked, just before it starts; else
    /// nothing starts and no run begins.
    pub fn start(
        spec: RunSpec,
        sink: impl LineSink,
        runs: Entity<Runs>,
        host: Arc<dyn ProcessHost>,
        cx: &mut App,
    ) -> Task<Result<Entity<RunProcess>, Refused>> {
        let cwd = spec.cwd.clone();
        cx.spawn(async move |cx| {
            let resolved = cx
                .background_spawn(async move { dunce::canonicalize(&cwd).ok() })
                .await;
            cx.update(|cx| {
                let trusted = resolved
                    .as_deref()
                    .is_some_and(|folder| kiln_shell::trust::decided(folder, cx) == Some(true));
                let Some(cwd) = resolved.filter(|_| trusted) else {
                    return Err(Refused::Untrusted(task_run::untrusted_message()));
                };
                let spec = RunSpec { cwd, ..spec };
                Ok(cx.new(|cx| Self::new(spec, Box::new(sink), runs, host, cx)))
            })
        })
    }

    fn new(
        spec: RunSpec,
        sink: Box<dyn LineSink>,
        runs: Entity<Runs>,
        host: Arc<dyn ProcessHost>,
        cx: &mut Context<Self>,
    ) -> Self {
        let run = runs.update(cx, |runs, cx| runs.begin(spec.kind, spec.title.clone(), cx));
        let shared = Arc::new(Shared::default());
        let (sender, messages) = async_channel::bounded(BATCHES_IN_FLIGHT);
        let program = spec.program.to_string_lossy().into_owned();
        let stopper = {
            let shared = shared.clone();
            spawn_thread(verbatim!("run process stop"), move || {
                stop_when_cancelled(&shared)
            })
        };
        let runner = stopper.and_then(|()| {
            let (runner_shared, sender) = (shared.clone(), sender.clone());
            let started = spawn_thread(verbatim!("run process"), move || {
                run_to_end(spec, &*host, sink, runner_shared, &sender)
            });
            if started.is_err() {
                shared.finish();
            }
            started
        });
        if let Err(error) = runner {
            let error = error.to_string();
            let said = tr!(
                "workbench-workbench-filter-cant-run",
                program = program,
                error = error
            );
            // Room for both: nothing else is sent.
            let _ = sender.try_send(Message::CantRun(said.into()));
            let ended = Message::Ended {
                end: RunEnd::Failed { code: None },
                code: None,
            };
            let _ = sender.try_send(ended);
        }
        drop(sender);
        let messages = cx.spawn(async move |this, cx| {
            while let Ok(message) = messages.recv().await {
                if this.update(cx, |this, cx| this.apply(message, cx)).is_err() {
                    break;
                }
            }
        });
        let quit = cx.on_app_quit(|this, _| {
            this.shared.quit();
            async {}
        });
        // Its run is over once nobody holds it: the program's stopped below.
        let released = cx.on_release(|this, cx| {
            if this.end.is_none() {
                let run = this.run;
                let finish = |runs: &mut Runs, cx: &mut Context<Runs>| {
                    runs.finish(run, RunEnd::Cancelled, None, cx)
                };
                this.runs.update(cx, finish).ok();
            }
        });
        Self {
            run,
            runs: runs.downgrade(),
            output: RunOutput::default(),
            progress: None,
            summary: RunSummary::None,
            summarised: false,
            end: None,
            shared,
            _messages: messages,
            _hooks: [quit, released],
        }
    }

    /// Its run in the workbench's [`Runs`].
    pub fn run(&self) -> RunId {
        self.run
    }

    /// The output kept so far.
    pub fn output(&self) -> &RunOutput {
        &self.output
    }

    /// How the run ended, once it has.
    pub fn end(&self) -> Option<RunEnd> {
        self.end
    }

    /// Stops the program and everything it started: `SIGTERM` to its tree,
    /// `SIGKILL` [`GRACE`] later. The run is cancelled now, unless it had
    /// ended already, whatever the program's end turns out to be.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.shared.cancel();
        if self.end.is_none() {
            self.end = Some(RunEnd::Cancelled);
            let run = self.run;
            (self.runs)
                .update(cx, |runs, cx| runs.finish(run, RunEnd::Cancelled, None, cx))
                .ok();
            cx.notify();
        }
    }

    fn apply(&mut self, message: Message, cx: &mut Context<Self>) {
        match message {
            // Cancelled already.
            Message::Ended { .. } if self.end.is_some() => {}
            Message::Batch { lines, updates } => {
                self.output.append(lines);
                if !updates.is_empty() {
                    for update in updates {
                        match update {
                            RunUpdate::Progress(progress) => self.progress = progress,
                            RunUpdate::Summary(summary) => {
                                self.summary = summary;
                                self.summarised = true;
                            }
                        }
                    }
                    let (run, progress, summary) = (self.run, self.progress, self.summary.clone());
                    (self.runs)
                        .update(cx, |runs, cx| runs.update(run, progress, summary, cx))
                        .ok();
                }
            }
            Message::CantRun(said) => self.output.extend([OutputLine {
                stream: Stream::Stderr,
                text: said,
                at: Duration::ZERO,
                ends: true,
            }]),
            Message::Ended { end, code } => {
                self.end = Some(end);
                let summary = match (self.summarised, code) {
                    (false, Some(code)) => Some(RunSummary::Exit(code)),
                    _ => None,
                };
                let run = self.run;
                (self.runs)
                    .update(cx, |runs, cx| runs.finish(run, end, summary, cx))
                    .ok();
            }
        }
        cx.notify();
    }
}

impl Drop for RunProcess {
    /// A program nobody holds any more is stopped, as a cancel stops it.
    fn drop(&mut self) {
        self.shared.cancel();
    }
}

/// Runs `spec` on `host` to its end, or until it's cancelled, on the
/// runner's thread: see the module docs.
fn run_to_end(
    spec: RunSpec,
    host: &dyn ProcessHost,
    mut sink: Box<dyn LineSink>,
    shared: Arc<Shared>,
    sender: &async_channel::Sender<Message>,
) {
    let send = |message| sender.send_blocking(message).is_ok();
    let stdio = ProcStdio {
        stdin: Pipe::Null,
        stdout: Pipe::Piped,
        stderr: match spec.merged {
            true => ErrPipe::Stdout,
            false => ErrPipe::Piped,
        },
    };
    let proc_spec = ProcSpec {
        program: spec.program.clone(),
        args: spec.args.clone(),
        env: spec.env.clone(),
        cwd: spec.cwd.clone(),
        stdio,
    }
    .on_login_path(host);
    let started = Instant::now();
    let spawned = {
        let mut state = shared.state();
        if shared.cancelled() {
            None
        } else {
            let spawned = host.spawn(proc_spec);
            if let Ok(io) = &spawned {
                state.tree = Some(io.kill.clone());
            }
            Some(spawned)
        }
    };
    let mut io = match spawned {
        Some(Ok(io)) => io,
        Some(Err(error)) => {
            let program = spec.program.to_string_lossy().into_owned();
            let error = error.to_string();
            let said = tr!(
                "workbench-workbench-filter-cant-run",
                program = program,
                error = error
            );
            shared.finish();
            send(Message::CantRun(said.into()));
            send(Message::Ended {
                end: RunEnd::Failed { code: None },
                code: None,
            });
            return;
        }
        None => {
            shared.finish();
            send(Message::Ended {
                end: RunEnd::Cancelled,
                code: None,
            });
            return;
        }
    };
    #[cfg(unix)]
    let (stdout_link, stderr_link) = (io.stdout_link.take(), io.stderr_link.take());
    let stdout = io.stdout.take().map(UpToGap::new);
    let stderr = io.stderr.take().map(UpToGap::new);
    #[cfg(unix)]
    for (pipe, link) in [(&stdout, stdout_link), (&stderr, stderr_link)] {
        if let (Some(pipe), Some(link)) = (pipe, link) {
            pipe.watch(link);
        }
    }
    let tree = &mut io.exited;
    let (lines, read) = mpsc::sync_channel(LINES_IN_FLIGHT);
    let mut reader_error = read_lines(stdout, Stream::Stdout, started, lines.clone())
        .and_then(|()| read_lines(stderr, Stream::Stderr, started, lines))
        .err();
    let mut pending: Vec<OutputLine> = Vec::new();
    let mut pending_size = 0;
    let mut delivered: Option<Instant> = None;
    let mut read_all = false;
    let stopped = loop {
        if let Some(error) = reader_error.take() {
            // Output nobody reads can't be parsed, so it can't have passed.
            let program = spec.program.to_string_lossy().into_owned();
            let error = error.to_string();
            let said = tr!(
                "workbench-workbench-filter-cant-run",
                program = program,
                error = error
            );
            shared.cancel();
            if !send(Message::CantRun(said.into())) {
                break RunEnd::Cancelled;
            }
            break RunEnd::Failed { code: None };
        }
        if shared.cancelled() {
            break RunEnd::Cancelled;
        }
        if read_all || pending_size >= BATCH_CAP {
            // Nothing to read, or no room: the readers wait meanwhile.
            thread::sleep(POLL);
        } else {
            let mut next = read.recv_timeout(POLL);
            loop {
                match next {
                    Ok(line) => {
                        pending_size += line.size();
                        pending.push(line);
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        read_all = true;
                        break;
                    }
                }
                if pending_size >= BATCH_CAP {
                    break;
                }
                next = read.try_recv().map_err(|error| match error {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                });
            }
        }
        // Whether the program has exited, still unreaped on Unix. One that
        // can't be told counts as exited rather than be asked forever: its
        // wait then fails the run.
        let over = read_all && !matches!(tree.try_wait(), Ok(None));
        let since = delivered.map(|at| at.elapsed());
        let due = since.is_none_or(|since| since >= BATCH_INTERVAL);
        if !pending.is_empty() && (due || over) {
            if let Some(since) = since.filter(|_| !due) {
                // The last batch keeps its distance from the one before.
                thread::sleep(BATCH_INTERVAL - since);
            }
            let lines = std::mem::take(&mut pending);
            pending_size = 0;
            let batch = panic::catch_unwind(AssertUnwindSafe(|| deliver(lines, sink.as_mut())));
            let Ok(batch) = batch else {
                log::error!("a run's line sink panicked: its program is stopped");
                shared.cancel();
                break RunEnd::Failed { code: None };
            };
            delivered = Some(Instant::now());
            if !publish(sender, batch, &shared) {
                // Cancelled while the main thread was behind, or nobody's
                // listening: the run's gone.
                shared.cancel();
                break RunEnd::Cancelled;
            }
        }
        if over && pending.is_empty() {
            if !shared.cancelled() {
                let said = panic::catch_unwind(AssertUnwindSafe(|| sink.end()));
                let Ok(updates) = said else {
                    log::error!("a run's line sink panicked at its end: its run failed");
                    shared.cancel();
                    break RunEnd::Failed { code: None };
                };
                let batch = Message::Batch {
                    lines: RunOutput::default(),
                    updates,
                };
                if !publish(sender, batch, &shared) {
                    shared.cancel();
                    break RunEnd::Cancelled;
                }
            }
            let mut state = shared.state();
            if shared.cancelled() {
                // The stopper has the tree: it may have members left.
                break RunEnd::Cancelled;
            }
            state.tree = None;
            state.finished = true;
            drop(state);
            shared.changed.notify_all();
            // Reaped, and what it left running in its tree killed.
            let (end, code) = match tree.wait() {
                Ok(status) => match status.code() {
                    Some(0) => (RunEnd::Passed, Some(0)),
                    code => (RunEnd::Failed { code }, code),
                },
                Err(_) => (RunEnd::Failed { code: None }, None),
            };
            send(Message::Ended { end, code });
            return;
        }
    };
    // What's still to read is nobody's now: the readers stop at their next
    // line.
    drop((read, pending));
    // The program is reaped once the stopper has killed its tree.
    let mut state = shared.state();
    while !state.killed {
        state = shared.wait(state);
    }
    state.tree = None;
    drop(state);
    let _ = tree.kill();
    send(Message::Ended {
        end: stopped,
        code: None,
    });
}

/// Sends `message` to the main thread, waiting while it's behind, unless the
/// run is cancelled meanwhile: false then, or if nobody's listening.
fn publish(sender: &async_channel::Sender<Message>, message: Message, shared: &Shared) -> bool {
    let mut message = message;
    loop {
        match sender.try_send(message) {
            Ok(()) => return true,
            Err(async_channel::TrySendError::Closed(_)) => return false,
            Err(async_channel::TrySendError::Full(back)) => {
                if shared.cancelled() {
                    return false;
                }
                message = back;
                thread::sleep(POLL);
            }
        }
    }
}

/// Hands `lines` to `sink` and keeps the newest of them that fit the cap.
fn deliver(lines: Vec<OutputLine>, sink: &mut dyn LineSink) -> Message {
    let mut updates = Vec::new();
    for line in &lines {
        updates.extend(match line.ends {
            true => sink.line(line.stream, &line.text, line.at),
            false => sink.fragment(line.stream, &line.text, line.at),
        });
    }
    updates.extend(sink.batch_end());
    let mut kept = RunOutput::default();
    kept.extend(lines);
    Message::Batch {
        lines: kept,
        updates,
    }
}

/// A program's pipe, its reads stopping where output was lost: at a gap in
/// a remote one's, a read says the pipe has ended, once, with [`Self::lost`]
/// saying how much went, and the next reads go on past it.
struct UpToGap {
    pipe: Box<dyn Read + Send>,
    /// The bytes lost and not yet taken.
    lost: Arc<AtomicU64>,
    /// What was read past the gap, still to be given.
    past: Vec<u8>,
}

impl UpToGap {
    fn new(pipe: Box<dyn Read + Send>) -> Self {
        Self {
            pipe,
            lost: Arc::default(),
            past: Vec::new(),
        }
    }

    /// Has the pipe's link tell of its gaps.
    #[cfg(unix)]
    fn watch(&self, link: Box<dyn FnOnce(LinkWatch) + Send>) {
        let total = self.lost.clone();
        link(Box::new(move |notice| {
            if let LinkNotice::Gap { lost } = notice {
                total.fetch_add(lost, Ordering::SeqCst);
            }
        }));
    }
}

impl Read for UpToGap {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.past.is_empty() {
            let n = buf.len().min(self.past.len());
            buf[..n].copy_from_slice(&self.past[..n]);
            self.past.drain(..n);
            return Ok(n);
        }
        let n = self.pipe.read(buf)?;
        // Told inside that read: what it gave comes after the gap.
        if self.lost.load(Ordering::SeqCst) > 0 {
            self.past = buf[..n].to_vec();
            return Ok(0);
        }
        Ok(n)
    }
}

/// Reads `pipe`'s lines on a thread of its own, each to `lines` with when it
/// was read, until the pipe closes or nobody's listening: an error if the
/// thread couldn't start, and the pipe, dropped, is unread.
fn read_lines(
    pipe: Option<UpToGap>,
    stream: Stream,
    started: Instant,
    lines: mpsc::SyncSender<OutputLine>,
) -> std::io::Result<()> {
    let Some(pipe) = pipe else {
        return Ok(());
    };
    let total = pipe.lost.clone();
    let read = move || {
        let mut reader = BufReader::new(pipe);
        let mut bytes = Vec::new();
        // The last part sent didn't end its line.
        let mut open = false;
        loop {
            bytes.clear();
            let read = (&mut reader)
                .take(MAX_LINE as u64)
                .read_until(b'\n', &mut bytes);
            let lost = total.swap(0, Ordering::SeqCst);
            let line = |text, ends| OutputLine {
                stream,
                text,
                at: started.elapsed(),
                ends,
            };
            if matches!(read, Ok(n) if n > 0) {
                let newline = bytes.last() == Some(&b'\n');
                if newline {
                    bytes.pop();
                    if bytes.last() == Some(&b'\r') {
                        bytes.pop();
                    }
                }
                // A part cut at `MAX_LINE`, or the last line, ending unended;
                // one cut short by a gap ends there.
                let ends = newline || lost > 0 || bytes.len() < MAX_LINE;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if lines.send(line(text, ends)).is_err() {
                    return;
                }
                open = !ends;
            }
            if lost > 0 {
                // A gap right after a part cut at `MAX_LINE` ends its line.
                if std::mem::take(&mut open) && lines.send(line(String::new(), true)).is_err() {
                    return;
                }
                let said = tr!("workbench-runs-output-lost", count = lost);
                if lines.send(line(said.into(), true)).is_err() {
                    return;
                }
            }
            match read {
                Ok(0) if lost == 0 => return,
                Err(_) => return,
                Ok(_) => {}
            }
        }
    };
    spawn_thread(verbatim!("run output"), read).inspect_err(|error| {
        log::warn!("couldn't read a run's {stream:?}: {error}");
    })
}

/// This machine's login shell, as fe-lsp's [`fe_lsp::LoginPath`] has it:
/// what a local window's programs are looked up on
/// ([`crate::workbench::local_hosts`]).
pub(crate) struct SystemLoginShell;

impl LoginShell for SystemLoginShell {
    fn path(&self) -> Option<OsString> {
        fe_lsp::LoginPath::system().path().map(OsStr::to_owned)
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        // A bare name is looked up on a `PATH`, whatever the folder.
        fe_lsp::LoginPath::system().resolve(Path::new(program), None, Path::new(""))
    }
}

/// What a run shows of a remote program whose link is lost (D § 7, § 11),
/// from the runner's thread down, with no window.
#[cfg(all(test, unix))]
mod link_tests {
    use super::*;
    use fe_remote_client::{Conn, Connection, RemoteHost};
    use fe_remote_proto::{BUILD, Config, Link, Location, Mux, PathBytes, Resume};
    use std::thread::JoinHandle;
    use tenmoku_server::{Daemon, Paths};

    const WAIT: Duration = Duration::from_secs(30);

    struct Ignore;

    impl LineSink for Ignore {
        fn line(&mut self, _: Stream, _: &str, _: Duration) -> Vec<RunUpdate> {
            Vec::new()
        }
    }

    fn connect(daemon: &Daemon, resume: Option<Resume>) -> (Connection, JoinHandle<()>) {
        let (ours, theirs) = Link::pipe().unwrap();
        let daemon = daemon.clone();
        let served = thread::spawn(move || {
            let _ = daemon.serve(theirs);
        });
        let config = Config {
            heartbeat: None,
            ..Config::default()
        };
        let location = Location {
            destination: "test".into(),
            path: PathBytes(b"/".to_vec()),
        };
        let (mux, welcome) = Mux::client(ours, config, location, resume).unwrap();
        (Connection::over(mux, welcome), served)
    }

    /// A run of `sh -c script` on a remote host, and what it tells the main
    /// thread.
    struct Run {
        daemon: Daemon,
        conn: Conn,
        host: RemoteHost,
        served: Option<JoinHandle<()>>,
        messages: async_channel::Receiver<Message>,
        lines: Vec<String>,
        // Holds the daemon's socket.
        _dir: tempfile::TempDir,
    }

    impl Run {
        fn start(script: &str) -> Run {
            // Short, for the socket's path.
            let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
            let paths = Paths::new(BUILD, Some(dir.path()), Some(dir.path())).unwrap();
            let daemon = Daemon::claim(paths, Default::default())
                .unwrap()
                .expect("no other daemon in the test's folder");
            let (connection, served) = connect(&daemon, None);
            let conn = Conn::new(connection);
            let host = RemoteHost::new(conn.clone());
            let (sender, messages) = async_channel::unbounded();
            let spec = RunSpec {
                kind: RunKind::Build,
                title: "test".into(),
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                cwd: dir.path().to_owned(),
                env: Vec::new(),
                merged: true,
            };
            let remote = host.clone();
            thread::spawn(move || {
                run_to_end(spec, &remote, Box::new(Ignore), Arc::default(), &sender)
            });
            Run {
                daemon,
                conn,
                host,
                served: Some(served),
                messages,
                lines: Vec::new(),
                _dir: dir,
            }
        }

        /// The next message, its lines kept: how the run ended, if it says.
        fn next(&mut self) -> Option<RunEnd> {
            let deadline = Instant::now() + WAIT;
            let message = loop {
                match self.messages.try_recv() {
                    Ok(message) => break message,
                    Err(_) => assert!(Instant::now() < deadline, "a message within the limit"),
                }
                thread::sleep(POLL);
            };
            match message {
                Message::Batch { lines, .. } => {
                    self.lines
                        .extend(lines.lines().map(|line| line.text.clone()));
                    None
                }
                Message::CantRun(said) => panic!("{said}"),
                Message::Ended { end, .. } => Some(end),
            }
        }

        fn until_line(&mut self, text: &str) {
            while !self.lines.iter().any(|line| line == text) {
                assert_eq!(self.next(), None);
            }
        }

        fn end(&mut self) -> RunEnd {
            loop {
                if let Some(end) = self.next() {
                    return end;
                }
            }
        }

        /// Drops the link, and waits for both ends to see it.
        fn hang_up(&mut self) {
            let connection = self.conn.current().unwrap();
            connection.shutdown();
            self.served.take().unwrap().join().unwrap();
            while connection.mux().lost().is_none() {
                thread::sleep(POLL);
            }
        }

        fn reconnect(&mut self) {
            let resume = Resume {
                session: self.conn.current().unwrap().welcome().session,
                streams: self.host.resume_streams(),
            };
            let (connection, served) = connect(&self.daemon, Some(resume));
            assert!(self.conn.reconnected(connection), "a fresh session");
            self.served = Some(served);
        }
    }

    fn fifo(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        path
    }

    #[test]
    fn a_run_says_how_much_was_lost_at_the_gap_and_carries_on() {
        let dir = tempfile::tempdir().unwrap();
        let go = fifo(dir.path(), "go");
        let written = fifo(dir.path(), "written");
        // 10 MB with nobody there, past the 8 MiB the host keeps.
        let mut run = Run::start(&format!(
            "echo ready; read x < {}; seq -f %0100.0f 1 100000; echo > {}; echo done",
            go.display(),
            written.display()
        ));
        run.until_line("ready");
        run.hang_up();
        std::fs::write(go, "go\n").unwrap();
        std::fs::read(written).unwrap();
        run.reconnect();
        assert_eq!(run.end(), RunEnd::Passed);

        let said: Vec<usize> = (run.lines.iter().enumerate())
            .filter(|(_, line)| line.ends_with("of output were lost while disconnected"))
            .map(|(at, _)| at)
            .collect();
        let [at] = said[..] else {
            panic!("one gap: {said:?}");
        };
        assert!(at > 0 && run.lines[0] == "ready", "at {at}");
        assert_eq!(run.lines.last().unwrap(), "done");
        assert!(run.lines.len() < 100_003, "{}", run.lines.len());
    }

    #[test]
    fn a_run_fails_once_no_connection_is_coming() {
        let mut run = Run::start("echo up; exec sleep 1000");
        run.until_line("up");
        run.hang_up();
        // As when the grace ends.
        run.conn.disconnected();
        assert_eq!(run.end(), RunEnd::Failed { code: None });
    }

    /// Gives `before`, then tells of a gap and gives `after`.
    struct Gappy {
        before: std::io::Cursor<Vec<u8>>,
        after: Option<&'static str>,
        watch: Arc<Mutex<Option<LinkWatch>>>,
    }

    impl Read for Gappy {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.before.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            let Some(after) = self.after.take() else {
                return Ok(0);
            };
            if let Some(watch) = self.watch.lock().unwrap().as_mut() {
                watch(LinkNotice::Gap { lost: 1 });
            }
            buf[..after.len()].copy_from_slice(after.as_bytes());
            Ok(after.len())
        }
    }

    /// What [`read_lines`] gives for a pipe with a gap after `before`, then
    /// `tial`.
    fn cut_after(before: &str) -> Vec<(String, bool)> {
        let watch = Arc::new(Mutex::new(None));
        let pipe = UpToGap::new(Box::new(Gappy {
            before: std::io::Cursor::new(before.into()),
            after: Some("tial\n"),
            watch: watch.clone(),
        }));
        pipe.watch(Box::new(move |told| *watch.lock().unwrap() = Some(told)));
        let (lines, read) = mpsc::sync_channel(LINES_IN_FLIGHT);
        read_lines(Some(pipe), Stream::Stdout, Instant::now(), lines).unwrap();
        read.iter().map(|l| (l.text, l.ends)).collect()
    }

    const LOST_ONE: &str = "1 byte of output was lost while disconnected";

    #[test]
    fn a_line_cut_by_a_gap_ends_there() {
        let expected = ["a", "par", LOST_ONE, "tial"];
        assert_eq!(
            cut_after("a\npar"),
            expected.map(|text| (text.to_owned(), true))
        );

        // Right after parts cut at `MAX_LINE`, which leave the line open.
        let part = "x".repeat(MAX_LINE);
        for parts in [1, 3] {
            let mut expected = vec![(part.clone(), false); parts];
            expected.extend(["", LOST_ONE, "tial"].map(|text| (text.to_owned(), true)));
            let read = cut_after(&part.repeat(parts));
            assert!(read == expected, "{parts} parts: {} lines", read.len());
        }
    }
}
