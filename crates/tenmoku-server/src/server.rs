//! The sessions (D § 3): one per client window, made at the handshake. A
//! session whose link drops stays for the grace, then is torn down: its
//! process groups and its resumable ptys' shells get TERM, and KILL
//! [`TERM_WAIT`] later. Its programs (`Open{Process}`, [`crate::process`])
//! are among them, and outlive a lost link until then.
//!
//! A session keeps its resumable ptys (D § 7, [`crate::pty`]) through the
//! grace. A `Hello.resume` of it lists the client's `recv_next` on each of
//! their channels: the `Welcome` answers each with the server's own, or
//! with the bytes lost past the cap, and the new link takes the channels
//! up before it serves any request, so each side resends from the other's
//! `recv_next`. A pty the client no longer lists is hung up.
//!
//! Its programs' resumable channels ([`process::Kept`]) are kept and
//! resumed the same way: their output read on through the grace, up to
//! [`process::PROCESS_KEPT`] per stream past what the client has
//! acknowledged, and a `Gap` past that. A channel the client no longer
//! lists is let go, as at its cancel and `End`; the program runs on, for
//! the client to reap or let go on channel 5. The grace's end lets them all
//! go, with the session's programs ended as ever.
//!
//! It keeps its resumable watches too ([`Watches`]), which go on recording
//! what changes while it's detached, for the client to take up again.
//!
//! One mutex guards everything, and one condvar says it changed: the reaper
//! waits on it for the next deadline, and [`Snapshot`] readers for what they
//! want to see. The clock wakes it too when a test moves it.

use crate::Config;
use crate::clock::Clock;
use crate::forward;
use crate::ports::{self, Roots};
use crate::process::{self, Processes, Splice, Table};
use crate::pty::{self, Kept};
use crate::services::{Services, Watches};
use crate::shim::Shim;
use fe_remote_proto::{
    Accept, ControlOp, HandshakeError, Hello, Incoming, IoError, IoKind, Link, Mux, OpenTarget,
    PathBytes, ResumeHandle, SessionToken, Status, StreamOffset, StreamResume, chan,
};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Between a session's TERM and its KILL (D § 3).
pub const TERM_WAIT: Duration = Duration::from_secs(2);
/// How many ended sessions [`Snapshot::torn_down`] remembers.
const TORN_DOWN_KEPT: usize = 16;
/// The longest [`Shared::wait_for`] waits, in real time: far past anything
/// a test waits for, so a broken one fails instead of hanging.
const MINUTE: Duration = Duration::from_secs(60);
const WAIT_LIMIT: Duration = Duration::from_secs(60);

/// What a daemon holds now, for its log and for tests.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The live sessions, oldest first.
    pub sessions: Vec<SessionInfo>,
    /// Sessions whose grace has ended, between their TERM and their KILL.
    pub ending: Vec<SessionToken>,
    /// Sessions whose groups have had their KILL, with leaders not yet
    /// reaped.
    pub reaping: Vec<SessionToken>,
    /// The last sessions to end, oldest first.
    pub torn_down: Vec<TornDown>,
    /// The daemon has stopped serving and let go of its lock.
    pub exited: bool,
}

impl Snapshot {
    pub fn session(&self, token: SessionToken) -> Option<&SessionInfo> {
        self.sessions.iter().find(|s| s.token == token)
    }
}

#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub token: SessionToken,
    /// `Hello.location`: the destination as the client typed it, and the
    /// project's path on this host.
    pub destination: String,
    pub path: PathBytes,
    /// Whether a link is serving it now. A detached session waits out its
    /// grace for a client to come back.
    pub attached: bool,
    /// The leaders' pids of its process groups, its programs' among them.
    pub groups: Vec<u32>,
    /// The channels of the resumable ptys it keeps for a resume.
    pub ptys: Vec<u16>,
    /// The resumable channels of its programs it keeps for a resume.
    pub process_channels: Vec<u16>,
    /// How many ptys on their way out it holds until their shells have
    /// gone, for its TERM and KILL: no resume answers them, and a pty in
    /// `ptys` may have one's channel.
    pub leaving: usize,
}

/// A session that has ended, and how each of its process groups' leaders
/// exited.
#[derive(Clone, Debug)]
pub struct TornDown {
    pub session: SessionToken,
    pub exits: Vec<(u32, ExitStatus)>,
}

pub(crate) struct Shared {
    pub(crate) config: Config,
    /// Whether a `Hello.reconnect_grace` sets its session's grace; else
    /// every session's is `config.grace`.
    hello_grace: bool,
    state: Mutex<State>,
    changed: Condvar,
    /// Moves of a manual clock wake the reaper through this.
    _wake: Arc<dyn Fn() + Send + Sync>,
    /// Itself, for the ptys a link opens, which its session keeps.
    me: std::sync::Weak<Shared>,
}

#[derive(Default)]
struct State {
    sessions: Vec<Session>,
    ending: Vec<Ending>,
    /// Sessions whose groups have had their KILL, with leaders not yet
    /// reaped.
    reaping: Vec<SessionToken>,
    torn_down: VecDeque<TornDown>,
    /// When the last session ended, or the daemon started.
    idle_since: Option<Instant>,
    /// The reaper has decided to exit: no more sessions are made.
    exiting: bool,
    exited: bool,
    /// The clock's time at the reaper's last finished pass.
    seen: Option<Instant>,
    next_conn: u64,
}

struct Session {
    token: SessionToken,
    destination: String,
    path: PathBytes,
    link: Attachment,
    /// How long it waits for its client once detached: from the `Hello`
    /// that last attached it, else `Config::grace`.
    grace: Duration,
    /// Its process groups' leaders. A leader is reaped only once its group
    /// has had its KILL: while it's unreaped, its pid, and so the group's
    /// id, can't be given to another process, so the signals can't land on
    /// a stranger.
    groups: Vec<Child>,
    /// Its programs, which link after link serves.
    processes: Arc<Table>,
    /// Its resumable ptys, kept through the grace.
    ptys: Vec<Kept>,
    /// The `tenmoku` command's socket, which link after link serves.
    shim: Arc<Shim>,
    /// Its programs' resumable channels, kept through the grace until the
    /// client's resume no longer lists them.
    process_channels: Vec<process::Kept>,
    /// Its resumable watches, which stop when it ends.
    watches: Arc<Watches>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Attachment {
    /// Served by the link the daemon numbered so.
    Attached(u64),
    /// Its link dropped then.
    Detached(Instant),
}

/// A session past its grace, waiting for its KILL.
struct Ending {
    session: SessionToken,
    groups: Vec<Child>,
    processes: Arc<Table>,
    ptys: Vec<Kept>,
    kill_at: Instant,
}

/// What a resume does with the session's ptys once its handshake is done.
#[derive(Default)]
struct Resumed {
    /// The channels the new link takes up.
    taken: Vec<Taken>,
    /// The ptys the client no longer lists, or whose resume it can't
    /// have: hung up.
    unwanted: Vec<Arc<pty::Control>>,
    /// The program channels the client no longer lists, or whose resume
    /// it can't have: let go.
    unwanted_channels: Vec<Splice>,
    /// The new link's number for the session's watches.
    link: u64,
}

/// A channel a resume takes up on the new link: the session's handle, the
/// client's side of it, what runs it, and whether the server's answer lost
/// output.
struct Taken {
    handle: ResumeHandle,
    client: StreamOffset,
    by: TakenBy,
    gap: bool,
}

/// What runs a channel a resume takes up.
enum TakenBy {
    Pty(Arc<pty::Control>),
    Process(Splice),
}

impl TakenBy {
    /// Wakes it to try again what it waits for: a send held while the
    /// resume's answer stood.
    fn poke(&self) {
        match self {
            TakenBy::Pty(control) => control.poke(),
            TakenBy::Process(splice) => splice.poke(),
        }
    }
}

impl Shared {
    /// Shared state whose sessions each wait the grace their `Hello` names,
    /// or `config.grace` when it names none: the daemon's.
    pub(crate) fn new(config: Config) -> Arc<Shared> {
        Shared::with(config, true)
    }

    /// Shared state whose every session waits `config.grace`, whatever its
    /// `Hello` names.
    pub(crate) fn fixed_grace(config: Config) -> Arc<Shared> {
        Shared::with(config, false)
    }

    fn with(config: Config, hello_grace: bool) -> Arc<Shared> {
        let now = config.clock.now();
        Arc::new_cyclic(|me: &std::sync::Weak<Shared>| {
            let weak = me.clone();
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                if let Some(shared) = weak.upgrade() {
                    // Taking the lock orders this after a waiter's look at
                    // the time.
                    let _st = shared.lock();
                    shared.changed.notify_all();
                }
            });
            config.clock.subscribe(&wake);
            Shared {
                config,
                hello_grace,
                state: Mutex::new(State {
                    idle_since: Some(now),
                    ..State::default()
                }),
                changed: Condvar::new(),
                _wake: wake,
                me: me.clone(),
            }
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn clock(&self) -> &Clock {
        &self.config.clock
    }

    /// Runs the handshake on `link` and serves the session it makes until
    /// the link is lost, when the session is left to its grace. `on_accept`
    /// runs once a `Hello` is taken, before the `Welcome` goes.
    pub(crate) fn serve_link(
        &self,
        link: Link,
        on_accept: impl FnOnce(),
    ) -> Result<SessionToken, HandshakeError> {
        let conn = {
            let mut st = self.lock();
            st.next_conn += 1;
            st.next_conn
        };
        let mut made = None;
        let mut taken = Vec::new();
        let mut unwanted = Vec::new();
        let mut unwanted_channels = Vec::new();
        let mut link_number = 0;
        let handshake = Mux::server(link, self.config.mux.clone(), |hello| {
            let (accept, resumed) = self.accept(hello, conn)?;
            made = Some(accept.session);
            (taken, unwanted) = (resumed.taken, resumed.unwanted);
            unwanted_channels = resumed.unwanted_channels;
            link_number = resumed.link;
            on_accept();
            Ok(accept)
        });
        let mux = match handshake {
            Ok((mux, _)) => mux,
            Err(e) => {
                // A session made for a link that then failed to start
                // waits for its client like any other, with every pty and
                // program channel it kept, and those keep to their caps
                // again.
                for t in &taken {
                    t.handle.withdraw_answer();
                    t.by.poke();
                }
                if let Some(token) = made {
                    self.detach(token, conn);
                }
                log!("a handshake failed: {e}");
                return Err(e);
            }
        };
        let token = made.expect("an accepted handshake made a session");
        // The client that has the session now has let these go.
        self.let_go(token, &unwanted);
        self.let_channels_go(token, &unwanted_channels);
        // Shared with the threads that answer `Open`.
        let mux = Arc::new(mux);
        // Before the first pty resumes: its shell may run `tenmoku` at once.
        let shim = self.shim(token);
        if let Some(shim) = &shim {
            shim.attach(conn, &mux);
        }
        // Before any request, so no new stream takes a resumed one's
        // channel, and before the pty sees the client's first resize.
        for t in taken {
            if let (true, TakenBy::Pty(control)) = (t.gap, &t.by) {
                control.owe_redraw();
            }
            if let Err(e) = mux.resume(&t.handle, StreamResume::From(t.client)) {
                // The link is lost already: the next one resumes it.
                log!("can't resume channel {}: {e}", t.client.chan);
                t.handle.withdraw_answer();
            }
            // A send held while the answer stood may go now.
            t.by.poke();
        }
        let hosts = (self.config.hosts)();
        let Some(shim) = shim else {
            log!("session {} ended before it was served", hex(token));
            return Ok(token);
        };
        let Some((table, watches)) = self.tables(token) else {
            // Its grace ran out between the handshake and here.
            log!("session {} ended before it was served", hex(token));
            return Ok(token);
        };
        let owner = pty::Owner {
            shared: self.me.upgrade().expect("a link is served through the Arc"),
            session: token,
            conn,
        };
        let procs = Arc::new(Processes {
            table,
            host: hosts.process.clone(),
            owner: owner.clone(),
        });
        // Its programs and the shells of the ptys it keeps, whichever link
        // opened them; a pty of this link's alone is held by its thread.
        let roots = Arc::new(Roots::new({
            let table = procs.table.clone();
            let shared = self.me.clone();
            move || {
                let mut pids = table.pids();
                if let Some(shared) = shared.upgrade() {
                    pids.extend(shared.kept_shells(token));
                }
                pids
            }
        }));
        let services = Services::new(hosts, watches, link_number, self.config.rooms.clone());
        let channels = Arc::new(forward::Channels::new());
        while let Some(incoming) = mux.accept() {
            if incoming.header.chan == chan::CONTROL {
                answer(&mux, &channels, &shim, &owner, &procs, &roots, incoming);
            } else if incoming.header.chan == chan::PROCESS {
                process::serve(&procs, incoming);
            } else if incoming.header.chan == chan::PORTS {
                ports::serve(&roots, incoming);
            } else {
                services.serve(incoming);
            }
        }
        shim.detach(conn);
        drop(services);
        let lost = mux.wait_lost();
        log!("session {} lost its link: {lost}", hex(token));
        self.detach(token, conn);
        Ok(token)
    }

    /// The session for `hello`: the one it resumes, if that one is waiting
    /// for its client, else a new one. A resumed session's ptys that the
    /// client lists are answered in `Welcome.streams`, and come back to be
    /// taken up on the new link; the rest are hung up.
    fn accept(&self, hello: &Hello, conn: u64) -> Result<(Accept, Resumed), String> {
        let mut st = self.lock();
        // A session whose grace is over is over, whether or not the reaper
        // has got to it yet.
        self.expire(&mut st, self.clock().now());
        self.changed.notify_all();
        if st.exiting {
            return Err("this tenmoku-server daemon is shutting down; connect again".into());
        }
        let resumed = hello.resume.as_ref().and_then(|r| {
            st.sessions
                .iter_mut()
                .find(|s| s.token == r.session && matches!(s.link, Attachment::Detached(_)))
        });
        let grace = self.grace(hello);
        let mut streams = Vec::new();
        let mut resumes = Resumed::default();
        let token = if let Some(session) = resumed {
            session.link = Attachment::Attached(conn);
            session.grace = grace;
            resumes.link = session.watches.relink();
            log!("session {} re-attached", hex(session.token));
            let wanted = hello.resume.as_ref().map_or(&[][..], |r| &r.streams[..]);
            // Nothing is let go of yet: a handshake that fails from here
            // leaves the session as it was, for the client's next try.
            // One on its way out isn't answered: a pty opened since may
            // have its channel.
            let ptys = (session.ptys.iter())
                .filter(|k| !k.control.leaving())
                .map(|k| (&k.handle, TakenBy::Pty(k.control.clone())));
            let channels = (session.process_channels.iter())
                .map(|k| (&k.handle, TakenBy::Process(k.splice.clone())));
            for (handle, by) in ptys.chain(channels) {
                let chan = handle.chan();
                let answered = match wanted.iter().find(|o| o.chan == chan) {
                    Some(client) => (handle.answer(client.recv_next))
                        .map(|answer| (*client, answer))
                        .inspect_err(|e| log!("can't resume channel {chan}: {e}"))
                        .ok(),
                    // The client has let it go.
                    None => None,
                };
                match (answered, by) {
                    (Some((client, answer)), by) => {
                        let gap = matches!(answer, StreamResume::Gap { .. });
                        streams.push(answer);
                        resumes.taken.push(Taken {
                            handle: handle.clone(),
                            client,
                            by,
                            gap,
                        });
                    }
                    (None, TakenBy::Pty(control)) => resumes.unwanted.push(control),
                    (None, TakenBy::Process(splice)) => resumes.unwanted_channels.push(splice),
                }
            }
            session.token
        } else {
            let token = loop {
                let token = SessionToken(random().map_err(|e| format!("no session token: {e}"))?);
                if st.sessions.iter().all(|s| s.token != token) {
                    break token;
                }
            };
            if let Some(r) = &hello.resume {
                log!(
                    "no session {} to resume: starting a new one",
                    hex(r.session)
                );
            }
            log!(
                "session {} for {} {}",
                hex(token),
                hello.location.destination,
                String::from_utf8_lossy(&hello.location.path.0)
            );
            st.sessions.push(Session {
                token,
                destination: hello.location.destination.clone(),
                path: hello.location.path.clone(),
                link: Attachment::Attached(conn),
                grace,
                groups: Vec::new(),
                processes: Table::new(),
                ptys: Vec::new(),
                shim: Arc::new(Shim::new(self.config.shim.clone())),
                process_channels: Vec::new(),
                watches: Arc::default(),
            });
            token
        };
        st.idle_since = None;
        self.changed.notify_all();
        Ok((
            Accept {
                session: token,
                streams,
            },
            resumes,
        ))
    }

    /// The grace a session `hello` attaches waits once detached: its
    /// `reconnect_grace` held to [`MIN_GRACE`](crate::MIN_GRACE)..=[`MAX_GRACE`](crate::MAX_GRACE), or
    /// `Config::grace` when it names none.
    fn grace(&self, hello: &Hello) -> Duration {
        match hello.reconnect_grace {
            Some(minutes) if self.hello_grace => {
                (MINUTE * minutes).clamp(crate::MIN_GRACE, crate::MAX_GRACE)
            }
            _ => self.config.grace,
        }
    }

    /// Hangs up `token`'s ptys that `controls` run. Each goes from the
    /// session once its shell has.
    fn let_go(&self, token: SessionToken, controls: &[Arc<pty::Control>]) {
        if controls.is_empty() {
            return;
        }
        // Each stays the session's until its shell has gone, which its
        // loop sees to (`pty::serve`), so one that ignores the hang-up still
        // gets the session's TERM and KILL.
        let st = self.lock();
        if let Some(session) = st.sessions.iter().find(|s| s.token == token) {
            for kept in &session.ptys {
                if controls.iter().any(|c| Arc::ptr_eq(c, &kept.control)) {
                    kept.control.hang_up();
                }
            }
        }
    }

    /// Lets `splices` go, which `token`'s session forgets.
    fn let_channels_go(&self, token: SessionToken, splices: &[Splice]) {
        for splice in splices {
            splice.let_go();
        }
        self.forget_process_channels(token, splices);
    }

    /// Keeps a resumable program's channels in `token`'s session, opened on
    /// the link numbered `conn`: false if that link no longer serves the
    /// session, whose client then can't know of them.
    pub(crate) fn keep_process_channels(
        &self,
        token: SessionToken,
        conn: u64,
        kept: Vec<process::Kept>,
    ) -> bool {
        let mut st = self.lock();
        let Some(session) = st.sessions.iter_mut().find(|s| s.token == token) else {
            return false;
        };
        if session.link != Attachment::Attached(conn) {
            return false;
        }
        session.process_channels.extend(kept);
        self.changed.notify_all();
        true
    }

    /// `token`'s session lets go of the program channels `splices` run.
    pub(crate) fn forget_process_channels(&self, token: SessionToken, splices: &[Splice]) {
        let mut st = self.lock();
        if let Some(session) = st.sessions.iter_mut().find(|s| s.token == token) {
            (session.process_channels)
                .retain(|kept| !splices.iter().any(|splice| splice.is(&kept.splice)));
            self.changed.notify_all();
        }
    }

    /// Starts `session`'s grace, unless another link has taken it since.
    fn detach(&self, token: SessionToken, conn: u64) {
        let now = self.clock().now();
        let mut st = self.lock();
        if let Some(s) = st.sessions.iter_mut().find(|s| s.token == token)
            && s.link == Attachment::Attached(conn)
        {
            s.link = Attachment::Detached(now);
            self.changed.notify_all();
        }
    }

    /// Keeps a resumable pty in `token`'s session, opened on the link
    /// numbered `conn`: false if that link no longer serves the session,
    /// whose client then can't know of it.
    pub(crate) fn keep_pty(&self, token: SessionToken, conn: u64, kept: Kept) -> bool {
        let mut st = self.lock();
        let Some(session) = st.sessions.iter_mut().find(|s| s.token == token) else {
            return false;
        };
        if session.link != Attachment::Attached(conn) {
            return false;
        }
        session.ptys.push(kept);
        self.changed.notify_all();
        true
    }

    /// The shells of the ptys `token`'s session keeps, while each runs.
    fn kept_shells(&self, token: SessionToken) -> Vec<u32> {
        let st = self.lock();
        (st.sessions.iter())
            .filter(|s| s.token == token)
            .flat_map(|s| s.ptys.iter().filter_map(|kept| kept.control.pid()))
            .collect()
    }

    /// The pty `control` runs has ended for good: its session lets go of
    /// it.
    pub(crate) fn forget_pty(&self, token: SessionToken, control: &Arc<pty::Control>) {
        let mut st = self.lock();
        if let Some(session) = st.sessions.iter_mut().find(|s| s.token == token) {
            session
                .ptys
                .retain(|kept| !Arc::ptr_eq(&kept.control, control));
            self.changed.notify_all();
        }
    }

    /// Spawns `command` as the leader of a new process group that belongs
    /// to `session`, and is torn down with it.
    pub(crate) fn spawn_group(
        &self,
        token: SessionToken,
        command: &mut Command,
    ) -> io::Result<u32> {
        let mut st = self.lock();
        self.expire(&mut st, self.clock().now());
        self.changed.notify_all();
        let session = st
            .sessions
            .iter_mut()
            .find(|s| s.token == token)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such session"))?;
        let child = command.process_group(0).spawn()?;
        let pid = child.id();
        session.groups.push(child);
        self.changed.notify_all();
        Ok(pid)
    }

    /// `session`'s programs, if it's live.
    fn shim(&self, token: SessionToken) -> Option<Arc<Shim>> {
        let st = self.lock();
        (st.sessions.iter().find(|s| s.token == token)).map(|s| s.shim.clone())
    }

    /// `session`'s programs and watches, if it's live.
    fn tables(&self, token: SessionToken) -> Option<(Arc<Table>, Arc<Watches>)> {
        let st = self.lock();
        let session = st.sessions.iter().find(|s| s.token == token)?;
        Some((session.processes.clone(), session.watches.clone()))
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        snapshot(&self.lock())
    }

    /// Waits until `seen` holds of the state, for up to a minute of real
    /// time. False if it never did.
    pub(crate) fn wait_for(&self, mut seen: impl FnMut(&Snapshot) -> bool) -> bool {
        let deadline = Instant::now() + WAIT_LIMIT;
        let mut st = self.lock();
        loop {
            if seen(&snapshot(&st)) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            st = (self.changed)
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Waits for the reaper to have acted on the clock's time now. With a
    /// manual clock, what it hasn't done by then it won't do until the
    /// clock moves again.
    pub(crate) fn settle(&self) -> bool {
        let target = self.clock().now();
        let mut st = self.lock();
        let deadline = Instant::now() + WAIT_LIMIT;
        while !st.exited && st.seen.is_none_or(|seen| seen < target) {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            st = (self.changed)
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }

    /// Whether the reaper has decided to exit, after which no session is
    /// made.
    pub(crate) fn exiting(&self) -> bool {
        self.lock().exiting
    }

    pub(crate) fn set_exited(&self) {
        self.lock().exited = true;
        self.changed.notify_all();
    }

    /// Ends sessions as their graces run out, until there are none and,
    /// with `linger`, none has come for that long since the last ended.
    /// Then no new session is made, and it returns.
    pub(crate) fn reap(self: &Arc<Self>, linger: Option<Duration>) {
        let mut st = self.lock();
        loop {
            let now = self.clock().now();
            self.expire(&mut st, now);
            let (due, waiting): (Vec<Ending>, Vec<Ending>) = std::mem::take(&mut st.ending)
                .into_iter()
                .partition(|e| now >= e.kill_at);
            st.ending = waiting;
            // Every due group has its KILL before any leader is waited for,
            // and the waits are off this loop: a leader stuck in the kernel
            // holds up only its own reaping.
            for mut ending in due {
                for leader in &ending.groups {
                    signal_group(leader, libc::SIGKILL);
                }
                ending.processes.kill();
                // Each pty's loop reaps its own shell as it ends.
                for kept in std::mem::take(&mut ending.ptys) {
                    kept.control.kill();
                }
                self.reap_on_a_thread(&mut st, ending);
            }
            let quiet = st.sessions.is_empty() && st.ending.is_empty();
            let lingered = match linger {
                None => true,
                Some(linger) => st
                    .idle_since
                    .is_some_and(|idle| after(idle, linger).is_some_and(|end| now >= end)),
            };
            st.seen = Some(now);
            if quiet && lingered {
                st.exiting = true;
                self.changed.notify_all();
                return;
            }
            self.changed.notify_all();
            let next = self.next_deadline(&st, linger);
            st = match (self.clock(), next) {
                (Clock::System, Some(next)) => {
                    (self.changed)
                        .wait_timeout(st, next.saturating_duration_since(now))
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                // A manual clock wakes us when it moves.
                _ => self.changed.wait(st).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    /// Waits on a thread of its own for the leaders of `ending`'s groups,
    /// which have had their KILL, and records how they exited. `st` is the
    /// caller's guard: the thread takes the lock only once it's released.
    fn reap_on_a_thread(self: &Arc<Self>, st: &mut State, ending: Ending) {
        let session = ending.session;
        let groups: Vec<u32> = (ending.groups.iter().map(Child::id))
            .chain(ending.processes.pids())
            .collect();
        let processes = ending.processes.clone();
        let shared = self.clone();
        st.reaping.push(session);
        let builder = std::thread::Builder::new().name("session-reaper".into());
        #[cfg(feature = "test-support")]
        let start = crate::testing::injected_reaper_failure(session);
        #[cfg(not(feature = "test-support"))]
        let start: io::Result<()> = Ok(());
        // `ending` moves in only once the thread has started.
        let spawned = start.and_then(|()| {
            builder.spawn(move || {
                let done = reaped(ending);
                let mut st = shared.lock();
                st.reaping.retain(|t| *t != done.session);
                record(&mut st, done);
                shared.changed.notify_all();
            })
        });
        let Err(e) = spawned else {
            return;
        };
        log!(
            "can't reap session {}'s process groups {groups:?}: {e}",
            hex(session)
        );
        // The leaders are dropped unreaped, and stay zombies until the
        // daemon exits: their groups have had their KILL all the same. The
        // session's programs need no thread of this: their keepers reap
        // them, those still starting included, and the teardown is
        // recorded once the last is reaped.
        let shared = self.clone();
        let account = processes.release(Box::new(move |exits| {
            let mut st = shared.lock();
            st.reaping.retain(|t| *t != session);
            record(&mut st, TornDown { session, exits });
            shared.changed.notify_all();
        }));
        if let Some(exits) = account {
            st.reaping.retain(|t| *t != session);
            record(st, TornDown { session, exits });
        }
    }

    /// Ends the detached sessions whose grace is over at `now`: TERM to
    /// each of their process groups, and KILL due [`TERM_WAIT`] after that
    /// TERM, however late it went. The linger counts from when the grace
    /// ended.
    fn expire(&self, st: &mut State, now: Instant) {
        let end = |s: &Session| match s.link {
            Attachment::Detached(since) => after(since, s.grace).filter(|end| now >= *end),
            Attachment::Attached(_) => None,
        };
        let (ended, live): (Vec<Session>, Vec<Session>) =
            (std::mem::take(&mut st.sessions).into_iter()).partition(|s| end(s).is_some());
        st.sessions = live;
        let mut last_end = None;
        for session in ended {
            let ended_at = end(&session).expect("an ended session's grace has an end");
            last_end = last_end.max(Some(ended_at));
            log!(
                "session {} ended: no client came back within {:?}",
                hex(session.token),
                session.grace
            );
            for group in &session.groups {
                signal_group(group, libc::SIGTERM);
            }
            // Nothing starts in it from here on.
            session.shim.stop();
            session.processes.terminate();
            // Nobody will read its programs' output.
            for kept in &session.process_channels {
                kept.splice.let_go();
            }
            for kept in &session.ptys {
                kept.control.terminate();
            }
            if session.groups.is_empty() && session.processes.is_empty() && session.ptys.is_empty()
            {
                record(
                    st,
                    TornDown {
                        session: session.token,
                        exits: Vec::new(),
                    },
                );
            } else {
                st.ending.push(Ending {
                    session: session.token,
                    groups: session.groups,
                    processes: session.processes,
                    ptys: session.ptys,
                    kill_at: now + TERM_WAIT,
                });
            }
        }
        if st.sessions.is_empty() && last_end.is_some() {
            st.idle_since = last_end;
        }
    }

    fn next_deadline(&self, st: &State, linger: Option<Duration>) -> Option<Instant> {
        let graces = st.sessions.iter().filter_map(|s| match s.link {
            Attachment::Detached(since) => after(since, s.grace),
            Attachment::Attached(_) => None,
        });
        let kills = st.ending.iter().map(|e| e.kill_at);
        let exit = match (linger, st.idle_since) {
            (Some(linger), Some(idle)) if st.sessions.is_empty() && st.ending.is_empty() => {
                after(idle, linger)
            }
            _ => None,
        };
        graces.chain(kills).chain(exit).min()
    }
}

fn after(at: Instant, wait: Duration) -> Option<Instant> {
    at.checked_add(wait)
}

fn snapshot(st: &State) -> Snapshot {
    Snapshot {
        sessions: (st.sessions.iter())
            .map(|s| SessionInfo {
                token: s.token,
                destination: s.destination.clone(),
                path: s.path.clone(),
                attached: matches!(s.link, Attachment::Attached(_)),
                groups: (s.groups.iter().map(Child::id))
                    .chain(s.processes.pids())
                    .collect(),
                ptys: (s.ptys.iter())
                    .filter(|kept| !kept.control.leaving())
                    .map(|kept| kept.handle.chan())
                    .collect(),
                process_channels: (s.process_channels.iter())
                    .map(|kept| kept.handle.chan())
                    .collect(),
                leaving: s.ptys.iter().filter(|kept| kept.control.leaving()).count(),
            })
            .collect(),
        ending: st.ending.iter().map(|e| e.session).collect(),
        reaping: st.reaping.clone(),
        torn_down: st.torn_down.iter().cloned().collect(),
        exited: st.exited,
    }
}

fn record(st: &mut State, done: TornDown) {
    if st.torn_down.len() == TORN_DOWN_KEPT {
        st.torn_down.pop_front();
    }
    st.torn_down.push_back(done);
}

/// Reaps the leaders of `ending`'s groups, which have had their KILL, and
/// its programs.
fn reaped(ending: Ending) -> TornDown {
    let mut exits: Vec<(u32, ExitStatus)> = (ending.groups.into_iter())
        .filter_map(|mut leader| {
            let pid = leader.id();
            match leader.wait() {
                Ok(status) => Some((pid, status)),
                Err(e) => {
                    log!("can't reap process group {pid}: {e}");
                    None
                }
            }
        })
        .collect();
    exits.extend(ending.processes.release_all());
    log!("session {} torn down", hex(ending.session));
    TornDown {
        session: ending.session,
        exits,
    }
}

/// `signal` to the group `leader` leads. One that has gone already is no
/// error: what's left of it is reaped with its leader.
fn signal_group(leader: &Child, signal: libc::c_int) {
    let Ok(pgid) = libc::pid_t::try_from(leader.id()) else {
        return;
    };
    // SAFETY: kill has no memory preconditions. The group's id is the
    // leader's pid, which stays this process's unreaped child.
    unsafe {
        libc::kill(-pgid, signal);
    }
}

/// Answers a request on the control channel. Only `Open` is one: of a
/// TCP connection to a loopback port (D § 8), or of a pty (D § 5).
fn answer(
    mux: &Arc<Mux>,
    channels: &Arc<forward::Channels>,
    shim: &Arc<Shim>,
    owner: &pty::Owner,
    procs: &Arc<Processes>,
    roots: &Arc<Roots>,
    incoming: Incoming,
) {
    let status = match incoming.op::<ControlOp>() {
        Ok(ControlOp::Open(OpenTarget::Tcp { host, port })) => {
            return forward::open(mux, channels, incoming, host, port);
        }
        Ok(ControlOp::Open(OpenTarget::Pty(open))) => {
            return pty::open(mux, channels, shim, owner, roots, incoming, open);
        }
        Ok(ControlOp::Open(OpenTarget::Process(open))) => {
            return process::open(mux, channels, procs, incoming, open);
        }
        Ok(ControlOp::OpenFiles(_)) => Status::Error(IoError {
            kind: IoKind::Unsupported,
            message: "files open at the client".into(),
        }),
        Err(e) => Status::Error(IoError {
            kind: IoKind::InvalidData,
            message: e.to_string(),
        }),
    };
    // A request cancelled or a link lost meanwhile needs no answer.
    let _ = incoming.stream.end(status);
}

/// 16 bytes from the system's random source.
pub(crate) fn random() -> io::Result<[u8; 16]> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// A session token, for the log.
pub(crate) fn hex(token: SessionToken) -> String {
    token.0[..6].iter().map(|b| format!("{b:02x}")).collect()
}
