//! A session's programs (D § 3: a session owns its processes): each one
//! started through the session's `ProcessHost`, numbered, and kept until
//! it is reaped, whatever becomes of the link that started it.
//!
//! The host's spawn runs outside the table's lock, so a launch that stalls
//! holds up neither the session's process control nor a teardown; the
//! table counts it meanwhile. Letting the session's programs go
//! ([`Table::release`]) waits for nothing: a program that starts once
//! they're let go is let go as it starts, and the teardown's account
//! comes once the last of them, those starting included, is reaped.
//!
//! Two threads per program. Its watcher waits for it to exit without
//! reaping it (`waitid` with `WNOWAIT`, as kiln-core's `ProcessTree`
//! waits), so the pid, and with it the group's id, stays the program's
//! while anything may still signal the group, and tells those waiting for
//! the exit. Its keeper owns its `ProcessExit`, the only thing that reaps
//! it, and does the orders that reap it as they come, through that:
//! a kill or a release (the client let it go, or the session ended) at
//! once, a cancel at once (TERM, then KILL at its deadline if any of the
//! group runs), and a wait once the watcher has seen the exit. Ending it
//! through its `ProcessExit` reaches a program that left its group too, as
//! `ProcessTree` kills its program itself as well as the group. An order
//! that comes while the keeper is busy with another hurries it through the
//! program's `ProcessKill`: a kill or a release kills the group and the
//! program itself, wherever it is, and a cancel with a nearer deadline
//! kills them then, so the keeper's wait or cancel ends at once.
//!
//! Once reaped, a program is forgotten: its id names nothing any more, so a
//! late signal reaches nothing.

use super::pipes::PipeOut;
use fe_host::{ProcSpec, ProcessExit, ProcessHost, ProcessKill};
use fe_remote_proto::{IoError, IoKind, ProcId, ProcStatus, ProcessData, Status, Stream};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// The stack of the threads that only wait: a program's watcher, and a
/// cancel's timer.
const WAITER_STACK: usize = 64 * 1024;
/// How long the watcher waits before asking again about a program that
/// reported a stop rather than an exit (macOS can, despite `WEXITED`).
const STOPPED_POLL: Duration = Duration::from_millis(10);

/// A session's programs.
pub(crate) struct Table {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    procs: BTreeMap<ProcId, Arc<Proc>>,
    /// The last id given.
    last: u64,
    /// The session is ending: nothing more starts.
    closed: bool,
    /// Starts whose spawn hasn't returned.
    starting: usize,
    /// The programs reaped since the session began to end, and how they
    /// exited: its teardown's account of them.
    ended: Vec<(u32, ExitStatus)>,
    /// The programs are let go: each that starts from now on is too.
    released: bool,
    /// Takes the teardown's account once the last program is reaped.
    accounted: Option<Account>,
}

/// Takes the pid and exit of each program reaped since the session began
/// to end.
pub(crate) type Account = Box<dyn FnOnce(Vec<(u32, ExitStatus)>) + Send>;

impl Inner {
    /// The account's taker, with the account, once the programs are let
    /// go and none is left or starting.
    fn settled(&mut self) -> Option<(Account, Vec<(u32, ExitStatus)>)> {
        if !(self.released && self.procs.is_empty() && self.starting == 0) {
            return None;
        }
        let account = self.accounted.take()?;
        Some((account, std::mem::take(&mut self.ended)))
    }
}

/// Gives `settled` its account, outside the table's lock.
fn settle(settled: Option<(Account, Vec<(u32, ExitStatus)>)>) {
    if let Some((account, ended)) = settled {
        account(ended);
    }
}

/// A program just started, and its pipes.
pub(crate) struct Started {
    pub(crate) proc: Arc<Proc>,
    pub(crate) stdin: Option<Box<dyn Write + Send>>,
    pub(crate) stdout: Option<PipeOut>,
    pub(crate) stderr: Option<PipeOut>,
}

impl Table {
    pub(crate) fn new() -> Arc<Table> {
        Arc::new(Table {
            inner: Mutex::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts `spec` through `host` as one of the session's programs, with
    /// a watcher and a keeper of its own. Fails, with nothing left running,
    /// if it can't start or the session is ending.
    pub(crate) fn spawn(
        self: &Arc<Self>,
        host: &dyn ProcessHost,
        spec: ProcSpec,
    ) -> io::Result<Started> {
        {
            let mut inner = self.lock();
            if inner.closed {
                return Err(ending());
            }
            inner.starting += 1;
        }
        let spawned = host.spawn(spec);
        let mut inner = self.lock();
        inner.starting -= 1;
        let io = match spawned {
            Ok(io) => io,
            Err(e) => {
                let settled = inner.settled();
                drop(inner);
                settle(settled);
                return Err(e);
            }
        };
        // In the table before its keeper can forget it, and before a
        // teardown waiting for the starts looks.
        let id = ProcId(inner.last + 1);
        inner.last = id.0;
        let proc = Arc::new(Proc {
            id,
            pid: io.pid,
            kill: io.kill,
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        inner.procs.insert(id, proc.clone());
        let (closed, released) = (inner.closed, inner.released);
        drop(inner);
        if released {
            // Started once the session's programs were let go: it goes as
            // they did, its keeper doing the order as it starts.
            proc.order(Order::Release, None);
        }
        proc.watch_exit();
        self.keep(&proc, io.exited)?;
        if closed {
            // Started as its session ended: the teardown ends it with the
            // rest.
            return Err(ending());
        }
        Ok(Started {
            proc,
            stdin: io.stdin,
            stdout: io.stdout.map(|reader| PipeOut::new(reader, io.stdout_fd)),
            stderr: io.stderr.map(|reader| PipeOut::new(reader, io.stderr_fd)),
        })
    }

    /// Starts `proc`'s keeper. If it can't start, the program is killed
    /// and reaped here, and forgotten.
    fn keep(self: &Arc<Self>, proc: &Arc<Proc>, exit: Box<dyn ProcessExit>) -> io::Result<()> {
        let (table, kept) = (self.clone(), proc.clone());
        // If the thread doesn't start, `exit` drops with it, which kills
        // and reaps the program.
        let keeper = thread::Builder::new()
            .name(format!("process-{}", proc.pid))
            .spawn(move || keep(&table, &kept, exit));
        keeper.inspect_err(|e| {
            self.forget(proc, None);
            proc.set_reaped(Err(IoError::from(e)));
        })?;
        Ok(())
    }

    pub(crate) fn get(&self, id: ProcId) -> Option<Arc<Proc>> {
        self.lock().procs.get(&id).cloned()
    }

    /// Forgets `proc`, now reaped: how it exited, if that's known, goes to
    /// the teardown once the session is ending, whatever reaped it (a
    /// teardown's kill can end a program mid-cancel, before it's let go).
    fn forget(&self, proc: &Proc, exited: Option<ExitStatus>) {
        let mut inner = self.lock();
        inner.procs.remove(&proc.id);
        if inner.closed
            && let Some(status) = exited
        {
            inner.ended.push((proc.pid, status));
        }
        let settled = inner.settled();
        drop(inner);
        settle(settled);
    }

    /// The pids of the programs not yet reaped.
    pub(crate) fn pids(&self) -> Vec<u32> {
        self.lock().procs.values().map(|p| p.pid).collect()
    }

    /// Whether it has no program, and none starting.
    pub(crate) fn is_empty(&self) -> bool {
        let inner = self.lock();
        inner.procs.is_empty() && inner.starting == 0
    }

    /// The session's teardown begins: nothing starts from now on, and each
    /// program's group gets TERM.
    pub(crate) fn terminate(&self) {
        let procs = {
            let mut inner = self.lock();
            inner.closed = true;
            inner.procs.values().cloned().collect::<Vec<_>>()
        };
        for proc in procs {
            proc.kill.terminate();
        }
    }

    /// KILL to each program's group.
    pub(crate) fn kill(&self) {
        let procs: Vec<_> = self.lock().procs.values().cloned().collect();
        for proc in procs {
            proc.kill.kill();
        }
    }

    /// Lets each program go, and each that starts from now on as it
    /// starts, waiting for none of them: their keepers kill and reap them.
    /// The teardown's account is the pid and exit of each reaped since the
    /// session was closed ([`Self::terminate`]): given now if none is left
    /// or starting, and otherwise taken by `account`, once the last is
    /// reaped, on the thread that reaped it.
    pub(crate) fn release(&self, account: Account) -> Option<Vec<(u32, ExitStatus)>> {
        let procs: Vec<_> = {
            let mut inner = self.lock();
            inner.released = true;
            if inner.procs.is_empty() && inner.starting == 0 {
                return Some(std::mem::take(&mut inner.ended));
            }
            inner.accounted = Some(account);
            inner.procs.values().cloned().collect()
        };
        for proc in procs {
            proc.order(Order::Release, None);
        }
        None
    }

    /// Lets each program go, as [`Self::release`] does, and waits for the
    /// last to be reaped: the teardown's account.
    pub(crate) fn release_all(&self) -> Vec<(u32, ExitStatus)> {
        let (account, accounted) = mpsc::channel();
        let now = self.release(Box::new(move |ended| {
            let _ = account.send(ended);
        }));
        // The taker goes only once it has the account.
        now.unwrap_or_else(|| accounted.recv().unwrap_or_default())
    }
}

fn ending() -> io::Error {
    io::Error::other("this session is ending")
}

/// What reaps a program.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Order {
    /// Waits for it, then kills what it left running.
    Wait,
    /// Kills its group now.
    Kill,
    /// TERM to its group, then KILL at the deadline if any of it runs.
    Cancel(Instant),
    /// Kills what's left of it: nobody holds it any more.
    Release,
}

/// What the keeper does with the program's `ProcessExit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Wait,
    Kill,
    Cancel(Instant),
}

/// One of a session's programs.
pub(crate) struct Proc {
    pub(crate) id: ProcId,
    pub(crate) pid: u32,
    pub(crate) kill: Arc<dyn ProcessKill>,
    state: Mutex<ProcState>,
    changed: Condvar,
}

#[derive(Default)]
struct ProcState {
    /// How it exited, once it has: reaped or not.
    exited: Option<ExitStatus>,
    /// Its exit can't be watched without reaping it (it isn't this
    /// process's child): the keeper waits for it, which reaps it.
    unwatched: bool,
    /// What the keeper is doing, once it's begun.
    acting: Option<Act>,
    /// How its reaping went, once it's done.
    reaped: Option<Result<ExitStatus, IoError>>,
    /// The orders that reap it, first come first: each gets the reaping's
    /// outcome.
    orders: VecDeque<(Order, Option<Stream>)>,
    /// The requests waiting for it to exit.
    watchers: Vec<Stream>,
    /// Pipes whose link was lost, held open until it's reaped.
    parked: Vec<Box<dyn Send>>,
}

impl ProcState {
    /// What the keeper should do now, if anything: a kill or a release
    /// first, then the nearest cancel, then a wait once the exit is known.
    fn due(&self) -> Option<Act> {
        let mut cancel: Option<Instant> = None;
        for (order, _) in &self.orders {
            match order {
                Order::Kill | Order::Release => return Some(Act::Kill),
                Order::Cancel(at) => cancel = Some(cancel.map_or(*at, |due| due.min(*at))),
                Order::Wait => {}
            }
        }
        if let Some(at) = cancel {
            return Some(Act::Cancel(at));
        }
        let waited = self.exited.is_some() && !self.orders.is_empty();
        (waited || self.unwatched).then_some(Act::Wait)
    }
}

impl Proc {
    fn lock(&self) -> MutexGuard<'_, ProcState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the watcher. Without one, the keeper's wait tells the exit,
    /// once it has reaped the program.
    fn watch_exit(self: &Arc<Self>) {
        let proc = self.clone();
        let watcher = thread::Builder::new()
            .name(format!("process-exit-{}", self.pid))
            .stack_size(WAITER_STACK)
            .spawn(move || match exited(proc.pid) {
                Ok(status) => proc.set_exited(status),
                // Not a child of this process (a test's host, say), or
                // reaped already.
                Err(e) => proc.set_unwatched(&e),
            });
        if let Err(e) = watcher {
            self.set_unwatched(&e);
        }
    }

    /// Answers `stream` once the program has exited, with how.
    pub(crate) fn watch(&self, stream: Stream) {
        let mut st = self.lock();
        let known = match (st.exited, &st.reaped) {
            (Some(status), _) => Ok(status),
            (None, Some(reaped)) => reaped.clone(),
            (None, None) => return st.watchers.push(stream),
        };
        drop(st);
        answer(&stream, &known);
    }

    /// Queues `order` for the keeper, answering `reply` once it's done: at
    /// once if the program is reaped already.
    pub(crate) fn order(self: &Arc<Self>, order: Order, reply: Option<Stream>) {
        let mut st = self.lock();
        if let Some(reaped) = st.reaped.clone() {
            drop(st);
            if let Some(reply) = reply {
                reply_to(&reply, order, &reaped);
            }
            return;
        }
        // The keeper takes an order as it comes; one that comes while it's
        // busy with another hurries it. The group's signals reach nothing
        // once the program is reaped.
        match (st.acting, order) {
            (None | Some(Act::Kill), _) | (_, Order::Wait) => {}
            (Some(_), Order::Kill | Order::Release) => {
                self.kill.kill();
            }
            (Some(Act::Wait), Order::Cancel(at)) => {
                self.kill.terminate();
                self.kill_at(at);
            }
            (Some(Act::Cancel(due)), Order::Cancel(at)) => {
                if at < due {
                    self.kill_at(at);
                }
            }
        }
        st.orders.push_back((order, reply));
        self.changed.notify_all();
    }

    /// Kills the group at `deadline` unless the program is reaped by then.
    fn kill_at(self: &Arc<Self>, deadline: Instant) {
        let proc = self.clone();
        let timer = thread::Builder::new()
            .name(format!("process-cancel-{}", self.pid))
            .stack_size(WAITER_STACK)
            .spawn(move || {
                let mut st = proc.lock();
                while st.reaped.is_none() {
                    let now = Instant::now();
                    if now >= deadline {
                        drop(st);
                        proc.kill.kill();
                        return;
                    }
                    st = (proc.changed.wait_timeout(st, deadline - now))
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
            });
        if timer.is_err() {
            // No grace without a timer: the group is killed now.
            self.kill.kill();
        }
    }

    /// Holds `pipe` open until the program is reaped.
    pub(crate) fn park(&self, pipe: Box<dyn Send>) {
        let mut st = self.lock();
        if st.reaped.is_none() {
            st.parked.push(pipe);
        }
    }

    fn set_exited(&self, status: ExitStatus) {
        let watchers = {
            let mut st = self.lock();
            // Reaped first: its reaping told them.
            if st.reaped.is_some() {
                return;
            }
            st.exited = Some(status);
            self.changed.notify_all();
            std::mem::take(&mut st.watchers)
        };
        for stream in watchers {
            answer(&stream, &Ok(status));
        }
    }

    fn set_unwatched(&self, e: &io::Error) {
        let mut st = self.lock();
        // Once the keeper is at it, it needs no watcher: it may well have
        // reaped the program already.
        if st.acting.is_none() {
            log!("process {}'s exit can't be watched: {e}", self.pid);
            st.unwatched = true;
            self.changed.notify_all();
        }
    }

    /// What to do next, waiting until something is due.
    fn next_act(&self) -> Act {
        let mut st = self.lock();
        loop {
            if let Some(act) = st.due() {
                st.acting = Some(act);
                return act;
            }
            st = (self.changed.wait(st)).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn set_reaped(&self, reaped: Result<ExitStatus, IoError>) {
        let (orders, watchers, parked) = {
            let mut st = self.lock();
            st.reaped = Some(reaped.clone());
            // Exited, whatever the watcher said: nothing of it runs.
            if st.exited.is_none() {
                st.exited = reaped.as_ref().ok().copied();
            }
            self.changed.notify_all();
            (
                std::mem::take(&mut st.orders),
                std::mem::take(&mut st.watchers),
                std::mem::take(&mut st.parked),
            )
        };
        drop(parked);
        // Left only if the watcher didn't tell them first.
        for stream in watchers {
            answer(&stream, &reaped);
        }
        for (order, reply) in orders {
            if let Some(reply) = reply {
                reply_to(&reply, order, &reaped);
            }
        }
    }
}

/// The keeper: does what reaps the program once it's due, and forgets it.
fn keep(table: &Table, proc: &Proc, mut exit: Box<dyn ProcessExit>) {
    let reaped = match proc.next_act() {
        Act::Wait => exit.wait(),
        Act::Kill => exit.kill(),
        Act::Cancel(deadline) => {
            exit.cancel_within(deadline.saturating_duration_since(Instant::now()))
        }
    };
    drop(exit);
    table.forget(proc, reaped.as_ref().ok().copied());
    proc.set_reaped(reaped.map_err(|e| IoError::from(&e)));
}

/// Waits for `pid`, a child of this process, to exit, without reaping it.
///
/// Its keeper may reap it meanwhile, once it has died (a kill or a cancel
/// doesn't wait for this): then this finds no such child, or, should the
/// pid already belong to a later child, waits for that one without reaping
/// it, and what it says is dropped, the program being reaped.
fn exited(pid: u32) -> io::Result<ExitStatus> {
    let id = libc::id_t::try_from(pid).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    loop {
        // SAFETY: `siginfo_t` is plain data, for which all zeroes is valid.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is valid for writes of a `siginfo_t`. `WNOWAIT`
        // leaves the program unreaped: its `ProcessExit` reaps it.
        let waited =
            unsafe { libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) };
        if waited == -1 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        // SAFETY: `waitid` filled in a child's state change.
        let status = unsafe { info.si_status() };
        // As `waitpid` encodes it, which `ExitStatus` reads.
        let raw = match info.si_code {
            libc::CLD_EXITED => (status & 0xff) << 8,
            libc::CLD_KILLED => status & 0x7f,
            libc::CLD_DUMPED => (status & 0x7f) | 0x80,
            _ => {
                thread::sleep(STOPPED_POLL);
                continue;
            }
        };
        return Ok(ExitStatus::from_raw(raw));
    }
}

/// Answers a request for the exit with `status`.
fn answer(stream: &Stream, status: &Result<ExitStatus, IoError>) {
    match status {
        Ok(status) => {
            if stream
                .send(&ProcessData::Status(ProcStatus(status.into_raw())))
                .is_ok()
            {
                let _ = stream.end(Status::Ok);
            }
        }
        Err(e) => {
            let _ = stream.end(Status::Error(e.clone()));
        }
    }
}

fn reply_to(reply: &Stream, order: Order, reaped: &Result<ExitStatus, IoError>) {
    match order {
        Order::Release => {
            let _ = reply.end(Status::Ok);
        }
        Order::Wait | Order::Kill | Order::Cancel(_) => answer(reply, reaped),
    }
}

pub(crate) fn not_found() -> Status {
    Status::Error(IoError {
        kind: IoKind::NotFound,
        message: "no such process in this session".into(),
    })
}
