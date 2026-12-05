// SPDX-License-Identifier: Apache-2.0

//! The host's process-spawning imports for plugins.
//!
//! A plugin runs a program only by a `process.spawn:<program>` grant (or `process.spawn:*`
//! narrowed to it), and only the file the grant was bound to: the absolute path recorded when it
//! was granted, never the name looked up again. The file's identity is checked again just
//! before each spawn, and a program that changed or went has its grant suspended, so the user
//! is asked again. The program gets its arguments as they are, never through a shell, the stdin
//! the plugin passes, and a minimal environment; its output is capped, and a run past its
//! deadline is killed. A run has its own limit, [`PROGRAM_DEADLINE`] (10 s), not the 100 ms call
//! deadline: the time a call waits on a run isn't charged to the call, and the runs of one call
//! share that limit. Everything before a launch comes out of that share and stops at its end: the
//! check of the program, the waiting for a suspension to reach the store (the writing goes on
//! elsewhere, until it is written), and the setup, after which no child starts.
//!
//! A background job may also start a program without waiting for it, under the same grants and
//! checks, and stream its stdio: `process.start`, in [`crate::process_stream`].

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use kiln_command::capability::{Capability, Target};
use kiln_core::platform::{OutputDrain, ProcessTree, StdinFeed};
use kiln_l10n::{tr, verbatim};

use wasmtime::component::Resource;

use crate::bindings::kiln::extension::process::{Child, Host, Output};
use crate::bindings::{Error, HostState};
use crate::grants::{
    self, GrantRecord, GrantStore, ProgramIdentity, Suspended, SuspensionWrite, SuspensionWriter,
};
use crate::jobs::{self, JobControl};
use crate::limits::{Limits, PROGRAM_DEADLINE};
use crate::process_stream::{self, Streams};

/// What the program runs of the call now running have used of its share, and what is left.
///
/// The runner arms it at each call's start with the call's budget and disarms it at the end;
/// [`HostState`]'s `spawn` charges each run's wall time to it, `net.fetch` each fetch's, and an
/// interactive call's waits on the app (`commands.invoke`, and the app's own imports that hand
/// work to its main thread) the time they waited. The runner moves the call's deadline back by
/// that time. Armed, a run is killed at the earlier of its own deadline and the
/// budget left. Unarmed, as with a [`State`] used without a runner, each run has its own deadline.
/// Clones share one budget.
#[derive(Clone, Default)]
pub struct ProgramBudget(Arc<BudgetCells>);

#[derive(Default)]
struct BudgetCells {
    armed: AtomicBool,
    /// Nanoseconds the call's runs may take in all.
    budget: AtomicU64,
    /// Nanoseconds the call's runs have taken.
    spent: AtomicU64,
    /// Nanoseconds of `spent` charged by [`ProgramBudget::charge_elsewhere`] and not yet taken by
    /// [`ProgramBudget::take_elsewhere`].
    elsewhere: AtomicU64,
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl ProgramBudget {
    /// Starts a call whose runs may take `budget` in all.
    pub fn arm(&self, budget: Duration) {
        self.0.spent.store(0, Ordering::Release);
        self.0.elsewhere.store(0, Ordering::Release);
        self.0.budget.store(nanos(budget), Ordering::Release);
        self.0.armed.store(true, Ordering::Release);
    }

    /// Ends the call: nothing is charged, and runs have their own deadlines again.
    pub fn disarm(&self) {
        self.0.armed.store(false, Ordering::Release);
        self.0.spent.store(0, Ordering::Release);
        self.0.elsewhere.store(0, Ordering::Release);
    }

    /// How long the running call's program runs have taken.
    pub fn spent(&self) -> Duration {
        Duration::from_nanos(self.0.spent.load(Ordering::Acquire))
    }

    /// `deadline` moved back by [`Self::spent`]: the call's deadline, which doesn't count the
    /// time its runs took. None when it is none, or too far off to name.
    pub fn extend(&self, deadline: Option<Instant>) -> Option<Instant> {
        deadline?.checked_add(self.spent())
    }

    /// What is left of the call's share, if a call is running: how much longer than its own
    /// deadline the call may still wait, on a program, a fetch or the app's main thread.
    pub fn remaining(&self) -> Option<Duration> {
        self.0.armed.load(Ordering::Acquire).then(|| {
            let left = (self.0.budget.load(Ordering::Acquire))
                .saturating_sub(self.0.spent.load(Ordering::Acquire));
            Duration::from_nanos(left)
        })
    }

    /// Charges `taken`, time the call waited on something other than itself, to the call's
    /// share, no more than is left of it, and returns what was charged: the time the call's
    /// deadline moves back by, so the time a call can exclude from its deadline is capped at its
    /// budget however many runs, fetches, waits or refusals it makes.
    pub fn charge(&self, taken: Duration) -> Duration {
        let armed = self.0.armed.load(Ordering::Acquire);
        let budget = self.0.budget.load(Ordering::Acquire);
        let mut charged = 0;
        let _ = self
            .0
            .spent
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |spent| {
                let most = if armed {
                    budget.saturating_sub(spent)
                } else {
                    u64::MAX
                };
                charged = nanos(taken).min(most);
                Some(spent.saturating_add(charged))
            });
        Duration::from_nanos(charged)
    }

    /// [`Self::charge`], by an import that can't move the store's [`HostState::deadline`] back
    /// itself, such as one the app serves outside this crate: what it charged is held until
    /// [`Self::take_elsewhere`] moves that deadline back by it, so every charge moves it once.
    pub fn charge_elsewhere(&self, taken: Duration) -> Duration {
        let charged = self.charge(taken);
        self.0.elsewhere.fetch_add(nanos(charged), Ordering::AcqRel);
        charged
    }

    /// What [`Self::charge_elsewhere`] charged since it was last taken, which the store's
    /// [`HostState::deadline`] doesn't count yet: an import that waits by that deadline moves it
    /// back by this first.
    pub fn take_elsewhere(&self) -> Duration {
        Duration::from_nanos(self.0.elsewhere.swap(0, Ordering::AcqRel))
    }
}

/// The `PATH` a spawned program gets on Unix: the system's own directories, not the app's.
/// See [`kiln_core::platform::system_path`] for this OS's.
pub const SYSTEM_PATH: &str = "/usr/bin:/bin";

/// How long a spawn waits, when its program neither wrote nor read, before looking again.
const IDLE: Duration = Duration::from_millis(2);

/// The process slice of [`HostState`]: the plugin's spawn grants, and how far a spawn may go.
pub struct State {
    record: GrantRecord,
    /// Where a suspension is recorded, the plugin's id there, and what writes to it.
    store: Option<(GrantStore, String, Arc<SuspensionWriter>)>,
    max_output: usize,
    deadline: Duration,
    environment: Vec<(OsString, OsString)>,
    /// The programs a job started with `process.start`, and the roots their `cwd` may name.
    pub(crate) streams: Streams,
}

impl Default for State {
    /// Grants nothing: every spawn is refused.
    fn default() -> Self {
        Self::new(GrantRecord::default(), &Limits::default())
    }
}

impl State {
    /// Spawns as `record` grants, each stream of output capped at `limits.max_read_bytes`, each
    /// run killed after [`PROGRAM_DEADLINE`], in [`minimal_environment`] taken from the app's.
    pub fn new(record: GrantRecord, limits: &Limits) -> Self {
        Self {
            record,
            store: None,
            max_output: limits.max_read_bytes,
            deadline: PROGRAM_DEADLINE,
            environment: minimal_environment(std::env::vars_os()),
            streams: Streams::default(),
        }
    }

    /// The roots preopened for the store, as host paths: a `process.start`'s `cwd` must lie in
    /// one. Without this, none does, and every `cwd` is refused. See
    /// [`process_stream::preopened`] for the roots a store's grants preopen.
    pub fn with_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.streams.set_roots(roots);
        self
    }

    /// [`Self::with_roots`] for the roots preopened for the store, as `fs::configure_roots`
    /// opened them: a `cwd` is resolved below their handles, so `process.start`'s authority is
    /// exactly the WASI preopens.
    pub fn with_preopened(mut self, roots: &[crate::fs::PreopenedRoot]) -> Self {
        self.streams.set_preopened(roots);
        self
    }

    /// Records a suspension in `store` too, under `plugin`, so the next load asks again.
    pub fn recorded_in(mut self, store: GrantStore, plugin: &str) -> Self {
        let writer = SuspensionWriter::of(&store);
        writer.start();
        self.store = Some((store, plugin.to_owned(), writer));
        self
    }

    /// Kills each run after `deadline` rather than [`PROGRAM_DEADLINE`].
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// The plugin's grants, less any suspended since.
    pub fn record(&self) -> &GrantRecord {
        &self.record
    }

    /// Runs the program granted as `program` with `args`, feeding it `stdin`, to completion.
    ///
    /// Its stdout and stderr are each cut at the cap, and a program still running when it writes
    /// past it is killed, so its status is none. One still running at the deadline is killed and
    /// the call fails: so does one whose output stays open past it, as when a program it started
    /// holds it. Either way nothing of the call's is left running in the host when it returns.
    pub fn spawn(
        &mut self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
    ) -> Result<Output, SpawnError> {
        self.spawn_within(program, args, stdin, None)
    }

    /// [`Self::spawn`], killed at the earlier of the run's deadline and `left`, what is left of
    /// the call's share of program time. The share runs from this call, so the time checking the
    /// program takes comes out of it: a run is refused when that used it up.
    pub fn spawn_within(
        &mut self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
        left: Option<Duration>,
    ) -> Result<Output, SpawnError> {
        self.spawn_from(program, args, stdin, left, Instant::now())
    }

    /// [`Self::spawn_within`] with `left` counted from `entered`, when the share was read.
    pub(crate) fn spawn_from(
        &mut self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
        left: Option<Duration>,
        entered: Instant,
    ) -> Result<Output, SpawnError> {
        self.spawn_watching(program, args, stdin, left, entered, None)
    }

    /// [`Self::spawn_from`], in a job whose `stop` it watches: once the job is being stopped,
    /// the run is killed and the spawn is [`SpawnError::Cancelled`].
    fn spawn_watching(
        &mut self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
        left: Option<Duration>,
        entered: Instant,
        stop: Option<&JobControl>,
    ) -> Result<Output, SpawnError> {
        let Prepared {
            command,
            path,
            ends,
        } = self.prepare(program, args, left, entered, stop)?;
        // No console window for a program run from a GUI app (`CREATE_NO_WINDOW`): set by
        // `ProcessTree::spawn` with the rest of the creation flags, in `run`.
        // The check took its time from the share too: what is left is the run's.
        let now = Instant::now();
        let own_end = now + self.deadline;
        let ends_at = ends.map_or(own_end, |ends| ends.min(own_end));
        let deadline = ends_at.saturating_duration_since(now);
        run(command, stdin, self.max_output, ends_at, stop).map_err(|failure| match failure {
            Failure::Io(source) => SpawnError::Io { path, source },
            Failure::TimedOut => SpawnError::TimedOut {
                program: program.to_owned(),
                deadline,
            },
            Failure::Cancelled => SpawnError::Cancelled {
                program: program.to_owned(),
            },
        })
    }

    /// Everything [`Self::spawn_watching`] does before a launch, which `process.start` shares:
    /// the grant, the check of the program the grant was bound to (a changed one is suspended),
    /// and its command, with `args` and the minimal environment. The check stops at the end of
    /// the share `left` (from `entered`), and in a job once the job is being stopped.
    pub(crate) fn prepare(
        &mut self,
        program: &str,
        args: &[String],
        left: Option<Duration>,
        entered: Instant,
        stop: Option<&JobControl>,
    ) -> Result<Prepared, SpawnError> {
        if stop.is_some_and(JobControl::is_cancelled) {
            return Err(SpawnError::Cancelled {
                program: program.to_owned(),
            });
        }
        self.start_writer();
        let share_ends = left.map(|left| entered.checked_add(left));
        // What is left of the share now, if there is one: none is no limit but the run's own.
        let share = || {
            share_ends.map(|ends| match ends {
                Some(ends) => ends.saturating_duration_since(Instant::now()),
                None => Duration::MAX,
            })
        };
        let timed_out = |deadline| SpawnError::TimedOut {
            program: program.to_owned(),
            deadline,
        };
        let identity = self.granted(program)?;
        // A share already used up refuses before the program is checked, which reads the file.
        if share().is_some_and(|share| share.is_zero()) {
            return Err(timed_out(Duration::ZERO));
        }
        // Reading the program, and waiting for a suspension to be recorded, stop at its end too,
        // and in a job once the job is being stopped.
        let ends = share_ends.flatten();
        let cancelled = || SpawnError::Cancelled {
            program: program.to_owned(),
        };
        match check_watching(&identity, ends, stop) {
            Checked::TimedOut => return Err(timed_out(share().unwrap_or_default())),
            Checked::Cancelled => return Err(cancelled()),
            Checked::NoThread => {
                return Err(SpawnError::Io {
                    path: identity.path.clone(),
                    source: io::Error::other(TOO_MANY_CHECKS),
                });
            }
            Checked::Done(Err(suspended)) => {
                self.suspend(program, &identity, suspended, ends, stop);
                if stop.is_some_and(JobControl::is_cancelled) {
                    return Err(cancelled());
                }
                return Err(SpawnError::Suspended {
                    program: program.to_owned(),
                    suspended,
                });
            }
            Checked::Done(Ok(())) => {}
        }
        let mut command = Command::new(&identity.path);
        command
            .args(args)
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)));
        Ok(Prepared {
            command,
            path: identity.path,
            ends,
        })
    }

    /// Withdraws `program`'s grant here at once, and hands the store's writer the record of that.
    /// This thread waits for it only until `by`, or for the run's own deadline with no share: past
    /// it the writing goes on without it, and is retried until it's done.
    fn suspend(
        &mut self,
        program: &str,
        identity: &ProgramIdentity,
        suspended: Suspended,
        by: Option<Instant>,
        stop: Option<&JobControl>,
    ) {
        log::warn!("process.spawn:{program}: {suspended}");
        self.record.suspend(program, suspended.reason);
        let Some((store, plugin, writer)) = &self.store else {
            return;
        };
        let written = writer.submit(SuspensionWrite {
            store: store.clone(),
            plugin: plugin.clone(),
            program: program.to_owned(),
            identity: identity.clone(),
            grant_token: self.record.grant_token(program).map(str::to_owned),
            reason: suspended.reason,
        });
        let Some(written) = written else {
            return;
        };
        let by = by.unwrap_or_else(|| Instant::now() + self.deadline);
        // In a job, it looks at the job every so often.
        let poll = stop.map(|_| jobs::STOP_POLL);
        loop {
            let left = by.saturating_duration_since(Instant::now());
            let waited = written.recv_timeout(poll.map_or(left, |poll| poll.min(left)));
            match waited {
                Ok(_) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout)
                    if Instant::now() < by && !stop.is_some_and(JobControl::is_cancelled) => {}
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
        log::warn!("process.spawn:{program}: its suspension isn't recorded yet");
    }

    /// Gives a writer that couldn't start another chance at what is queued for it.
    fn start_writer(&self) {
        if let Some((_, _, writer)) = &self.store {
            writer.start();
        }
    }

    /// What `program`'s grant is bound to, if it is granted and bound.
    fn granted(&self, program: &str) -> Result<ProgramIdentity, SpawnError> {
        if let Some(&reason) = self.record.suspended.get(program) {
            return Err(SpawnError::Suspended {
                program: program.to_owned(),
                suspended: Suspended { reason },
            });
        }
        let capability = Capability::ProcessSpawn(Target::Named(program.to_owned()));
        let not_granted = || SpawnError::NotGranted {
            program: program.to_owned(),
        };
        if !self.record.granted.allows(&capability) {
            return Err(not_granted());
        }
        // `process.spawn:*` allows any name, but only a name bound to a program runs.
        self.record
            .programs
            .get(program)
            .cloned()
            .ok_or_else(not_granted)
    }
}

impl Drop for State {
    /// Unloading a plugin is one more chance for a writer that couldn't start: what is queued
    /// outlives this state either way.
    fn drop(&mut self) {
        self.start_writer();
    }
}

impl Host for HostState {
    fn spawn(
        &mut self,
        program: String,
        args: Vec<String>,
        stdin: Option<Vec<u8>>,
    ) -> Result<Output, Error> {
        // A run isn't charged to the call: its wall time moves the call's deadline back, and
        // the call's runs share the budget the runner armed.
        let started = Instant::now();
        let ran = self.process.spawn_watching(
            &program,
            &args,
            stdin.as_deref(),
            self.program_runs.remaining(),
            started,
            self.jobs.control(),
        );
        let taken = started.elapsed();
        let charged = self.program_runs.charge(taken);
        self.deadline = self
            .deadline
            .and_then(|deadline| deadline.checked_add(charged));
        ran.map_err(SpawnError::into_error)
    }

    fn start(
        &mut self,
        program: String,
        args: Vec<String>,
        cwd: Option<String>,
    ) -> Result<Resource<Child>, Error> {
        process_stream::start(self, &program, &args, cwd.as_deref())
    }
}

/// What [`State::prepare`] readied for a launch.
pub(crate) struct Prepared {
    /// The program's command: its bound path, arguments and environment.
    pub(crate) command: Command,
    /// The bound path.
    pub(crate) path: PathBuf,
    /// When the call's share of program time ends, if it has one.
    pub(crate) ends: Option<Instant>,
}

/// Why [`State::spawn`] failed.
#[derive(Debug, thiserror::Error)]
pub enum SpawnError {
    /// No grant names the program, or none bound it to a file.
    NotGranted { program: String },
    /// The program changed or went since it was granted; nothing ran.
    Suspended {
        program: String,
        #[source]
        suspended: Suspended,
    },
    /// It ran past its deadline and was killed, or the call's share of program time ended
    /// before it started: then nothing ran.
    TimedOut { program: String, deadline: Duration },
    /// It ran in a job that is being stopped, and was killed, or never started.
    Cancelled { program: String },
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl SpawnError {
    /// As an import returns it: `denied` for a program not granted or suspended, else `failed`.
    pub fn into_error(self) -> Error {
        match self {
            Self::NotGranted { .. } | Self::Suspended { .. } => Error::Denied(self.to_string()),
            Self::TimedOut { .. } | Self::Io { .. } => Error::Failed(self.to_string()),
            Self::Cancelled { .. } => Error::Failed(jobs::CANCELLED.to_owned()),
        }
    }
}

/// In the active locale.
impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Self::NotGranted { program } => tr!("kiln-plugin-spawn-not-granted", program = program),
            Self::Suspended { program, suspended } => tr!(
                "kiln-plugin-spawn-suspended",
                program = program,
                reason = suspended.to_string()
            ),
            Self::TimedOut { program, deadline } => tr!(
                "kiln-plugin-spawn-timed-out",
                program = program,
                deadline = format!("{deadline:?}")
            ),
            Self::Cancelled { .. } => return f.write_str(jobs::CANCELLED),
            Self::Io { path, source } => tr!(
                "kiln-plugin-spawn-failed",
                path = path.display().to_string(),
                reason = source.to_string()
            ),
        })
    }
}

/// The environment a spawned program gets out of the app's, by this OS's rules:
/// [`kiln_core::platform::minimal_environment`].
pub fn minimal_environment(
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    kiln_core::platform::minimal_environment(environment)
}

enum Failure {
    Io(io::Error),
    TimedOut,
    /// The job it ran in is being stopped.
    Cancelled,
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// What [`check_watching`] found.
enum Checked {
    Done(Result<(), Suspended>),
    /// The share ended before the program was read through.
    TimedOut,
    /// The job is being stopped.
    Cancelled,
    /// No thread could check it: [`MAX_JOB_CHECKS`] are reading, or none started.
    NoThread,
}

/// How many jobs' program checks may be reading at once, those of stopped jobs still finishing
/// among them.
pub const MAX_JOB_CHECKS: usize = 8;

/// `failed`: past [`MAX_JOB_CHECKS`], or no thread to check on.
pub const TOO_MANY_CHECKS: &str = verbatim!("too many program checks of jobs running");

/// Jobs' program checks reading now.
static JOB_CHECKS: AtomicUsize = AtomicUsize::new(0);

/// How many jobs' program checks are reading now: a check goes on, on its own thread, until it
/// is done or its deadline passes, after its job has stopped waiting for it too.
pub fn job_checks() -> usize {
    JOB_CHECKS.load(Ordering::Acquire)
}

/// One of jobs' program checks reading, until dropped.
struct JobCheck;

impl JobCheck {
    fn start() -> Option<Self> {
        (JOB_CHECKS.fetch_update(Ordering::AcqRel, Ordering::Acquire, |checks| {
            (checks < MAX_JOB_CHECKS).then_some(checks + 1)
        }))
        .ok()
        .map(|_| Self)
    }
}

impl Drop for JobCheck {
    fn drop(&mut self) {
        JOB_CHECKS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Checks `identity`'s program, stopping at `ends`. In a job (`stop`) it is read on a thread of
/// its own while this one watches the job and `ends`: once the job is being stopped this
/// returns [`Checked::Cancelled`], and once `ends` passes [`Checked::TimedOut`], and the
/// reading ends on its own, by `ends`, counted against [`MAX_JOB_CHECKS`] until it does.
fn check_watching(
    identity: &ProgramIdentity,
    ends: Option<Instant>,
    stop: Option<&JobControl>,
) -> Checked {
    let check = move |identity: &ProgramIdentity| match ends {
        Some(ends) => grants::check_program_by(identity, ends),
        None => Ok(grants::check_program(identity)),
    };
    let done = |checked: Result<Result<(), Suspended>, grants::CheckTimedOut>| match checked {
        Ok(checked) => Checked::Done(checked),
        Err(grants::CheckTimedOut) => Checked::TimedOut,
    };
    let Some(stop) = stop else {
        return done(check(identity));
    };
    let Some(reading) = JobCheck::start() else {
        return Checked::NoThread;
    };
    let (sender, checked) = mpsc::channel();
    let identity = identity.clone();
    let spawned = thread::Builder::new().spawn(move || {
        sender.send(check(&identity)).ok();
        drop(reading);
    });
    if spawned.is_err() {
        return Checked::NoThread;
    }
    loop {
        let wait = ends.map_or(jobs::STOP_POLL, |ends| {
            ends.saturating_duration_since(Instant::now())
                .min(jobs::STOP_POLL)
        });
        match checked.recv_timeout(wait) {
            Ok(checked) => return done(checked),
            Err(RecvTimeoutError::Timeout) if stop.is_cancelled() => return Checked::Cancelled,
            Err(RecvTimeoutError::Timeout) if ends.is_some_and(|ends| Instant::now() >= ends) => {
                return Checked::TimedOut;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Checked::NoThread,
        }
    }
}

/// Runs `command` to completion, feeding it `stdin`, its stdout and stderr each kept to
/// `max_output` bytes: one still running when it writes past that is killed. It is killed too
/// at `deadline`, which is then [`Failure::TimedOut`]; and if the setup takes it there, nothing
/// starts.
///
/// The program's stdio are sockets rather than pipes, so this thread alone can feed and drain
/// them without blocking: when it returns, by any path, the host's ends close with it and no
/// reader or writer is left behind, whatever the program, or one it started, holds open.
///
/// The program runs as a [`ProcessTree`], so killing it kills what it started too, and when this
/// returns, by any path, nothing it started is left running: a program it started that holds
/// its output open still makes the run time out, but no longer outlives it. A kill here, at the
/// cap or the deadline, has no grace period: the run is already over, and the call waits on it.
fn run(
    mut command: Command,
    stdin: Option<&[u8]>,
    max_output: usize,
    deadline: Instant,
    stop: Option<&JobControl>,
) -> Result<Output, Failure> {
    let mut feed = match stdin {
        Some(bytes) => {
            let (feed, theirs) = StdinFeed::pair(bytes)?;
            command.stdin(theirs);
            Some(feed)
        }
        None => {
            command.stdin(Stdio::null());
            None
        }
    };
    let (stdout, theirs) = OutputDrain::pair()?;
    command.stdout(theirs);
    let (stderr, theirs) = OutputDrain::pair()?;
    command.stderr(theirs);
    #[cfg(test)]
    crate::tests::seams::during_setup();
    if Instant::now() >= deadline {
        return Err(Failure::TimedOut);
    }
    // A job stopped while it was set up starts nothing.
    if stop.is_some_and(JobControl::is_cancelled) {
        return Err(Failure::Cancelled);
    }
    #[cfg(test)]
    crate::tests::seams::launching();
    let mut child = ProcessTree::spawn(&mut command)?;
    // The command holds the program's ends: they must close here for its output to end.
    drop(command);
    let mut stdout = OutputDrain::new(stdout)?;
    let mut stderr = OutputDrain::new(stderr)?;
    if let Some(feed) = &mut feed {
        feed.start()?;
    }
    let mut status = None;
    loop {
        let mut moved = stdout.read(max_output)? | stderr.read(max_output)?;
        if let Some(fed) = &mut feed {
            match fed.write() {
                Some(written) => moved |= written,
                // The program closed its stdin, or it is all written: either way, done with it.
                None => feed = None,
            }
        }
        if stdout.over() || stderr.over() {
            // It may have exited since it was looked at; either way what it started is killed,
            // and it is reaped.
            drop(child.kill());
            status = Some(None);
        }
        if status.is_none()
            && let Some(exited) = child.try_wait()?
        {
            status = Some(exited.code());
        }
        if let Some(status) = status
            && (stdout.ended() && stderr.ended())
        {
            return Ok(Output {
                status,
                stdout: stdout.into_kept(),
                stderr: stderr.into_kept(),
            });
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(Failure::TimedOut);
        }
        // Returning kills it, and what it started.
        if stop.is_some_and(JobControl::is_cancelled) {
            return Err(Failure::Cancelled);
        }
        if !moved {
            thread::sleep(IDLE.min(deadline - now));
        }
    }
}

#[cfg(test)]
mod watching_tests {
    use std::time::Duration;

    use kiln_command::Grants;

    use super::*;
    use crate::grants::{GrantStore, resolve_program};
    use crate::jobs::Stop;
    use crate::tests::seams;

    #[test]
    fn a_job_cancelled_while_its_suspension_waits_to_be_written_stops_at_once() {
        let _programs = crate::tests::programs();
        let dir = std::env::temp_dir().join(format!(
            "kiln-plugin-watching-{}-suspension",
            std::process::id()
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        // This test's own program, granted as it isn't: its size is off by one, so the check
        // finds it changed and suspends it.
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap().to_owned();
        let mut identity = resolve_program(&name, exe.parent().unwrap().as_os_str()).unwrap();
        identity.size += 1;
        let granted: Grants = [Capability::ProcessSpawn(Target::Named(name.clone()))]
            .into_iter()
            .collect();
        let record = GrantRecord {
            version: Some((1, 0, 0)),
            granted,
            programs: [(name.clone(), identity)].into_iter().collect(),
            ..GrantRecord::default()
        };
        let store = GrantStore::new(dir.join("state/plugin-grants.toml"));
        let mut state =
            State::new(record, &Limits::default()).recorded_in(store.clone(), "acme.tool");
        // Its writer holds every write for a minute.
        seams::store(store.path(), |store| {
            store.held_until = Some(Instant::now() + Duration::from_secs(60));
        });

        let job = JobControl::default();
        let stopped = std::thread::scope(|scope| {
            let spawning = scope.spawn(|| {
                let share = Some(Duration::from_secs(60));
                state.spawn_watching(&name, &[], None, share, Instant::now(), Some(&job))
            });
            std::thread::sleep(Duration::from_millis(200));
            let cancelled = Instant::now();
            job.stop(Stop::Cancelled);
            let spawned = spawning.join().unwrap();
            (spawned, cancelled.elapsed())
        });
        let (spawned, took) = stopped;
        assert!(
            matches!(spawned, Err(SpawnError::Cancelled { .. })),
            "{spawned:?}"
        );
        assert!(took < Duration::from_secs(2), "{took:?}");
        seams::store(store.path(), |store| store.held_until = None);
    }
}
