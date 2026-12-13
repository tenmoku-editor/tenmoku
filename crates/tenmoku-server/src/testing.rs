//! Fault injection for this crate's tests (feature `test-support`).

use fe_remote_proto::SessionToken;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

static REAPERS_FAILING: AtomicUsize = AtomicUsize::new(0);
static SESSION_REAPERS_FAILING: Mutex<Vec<SessionToken>> = Mutex::new(Vec::new());

/// Makes the next `count` session-reaper threads fail to start, in every
/// daemon of this process.
pub fn fail_reaper_threads(count: usize) {
    REAPERS_FAILING.store(count, Ordering::SeqCst);
}

/// Makes the session-reaper thread of `session`'s teardown fail to start,
/// leaving every other session's be: for a test that runs beside others
/// tearing sessions down.
pub fn fail_reaper_thread_of(session: SessionToken) {
    let mut failing = SESSION_REAPERS_FAILING
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    failing.push(session);
}

pub(crate) fn injected_reaper_failure(session: SessionToken) -> io::Result<()> {
    let mut failing = SESSION_REAPERS_FAILING
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(at) = failing.iter().position(|s| *s == session) {
        failing.remove(at);
        return Err(io::Error::other("injected thread start failure"));
    }
    drop(failing);
    let took =
        REAPERS_FAILING.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    match took {
        Ok(_) => Err(io::Error::other("injected thread start failure")),
        Err(_) => Ok(()),
    }
}

static HOLD_POLLS_FAILING: AtomicUsize = AtomicUsize::new(0);

/// Makes the next `count` waits of a resumable pty that holds its exited
/// or terminated shell fail, in every daemon of this process.
pub fn fail_pty_hold_polls(count: usize) {
    HOLD_POLLS_FAILING.store(count, Ordering::SeqCst);
}

pub(crate) fn injected_hold_poll_failure() -> io::Result<()> {
    let took =
        HOLD_POLLS_FAILING.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    match took {
        Ok(_) => Err(io::Error::other("injected poll failure")),
        Err(_) => Ok(()),
    }
}

static PUMP_POLLS_FAILING: AtomicUsize = AtomicUsize::new(0);

/// Makes the next `count` waits of a pty's loop fail, in every daemon of
/// this process.
pub fn fail_pty_pump_polls(count: usize) {
    PUMP_POLLS_FAILING.store(count, Ordering::SeqCst);
}

pub(crate) fn injected_pump_poll_failure() -> io::Result<()> {
    let took =
        PUMP_POLLS_FAILING.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    match took {
        Ok(_) => Err(io::Error::other("injected poll failure")),
        Err(_) => Ok(()),
    }
}

static KEPT_PAUSING: Mutex<bool> = Mutex::new(false);
static KEPT_RESUMED: Condvar = Condvar::new();
static KEPT_PAUSED: AtomicUsize = AtomicUsize::new(0);

/// While on, a resumable pty's Open stops just after the session keeps the
/// pty, before it answers the client, in every daemon of this process.
pub fn pause_kept_ptys(on: bool) {
    *KEPT_PAUSING.lock().unwrap_or_else(PoisonError::into_inner) = on;
    KEPT_RESUMED.notify_all();
}

/// How many Opens have stopped at [`pause_kept_ptys`]'s pause so far.
pub fn kept_ptys_paused() -> usize {
    KEPT_PAUSED.load(Ordering::SeqCst)
}

pub(crate) fn kept_pty_pause() {
    let mut pausing = KEPT_PAUSING.lock().unwrap_or_else(PoisonError::into_inner);
    if *pausing {
        KEPT_PAUSED.fetch_add(1, Ordering::SeqCst);
    }
    while *pausing {
        pausing = (KEPT_RESUMED.wait(pausing)).unwrap_or_else(PoisonError::into_inner);
    }
}

/// A session served in this process, watching its ports on channel 7
/// (tests/port_detect_linux.rs, tests/port_detect_macos.rs).
pub struct PortsSession {
    pub client: fe_remote_proto::Mux,
    reports: fe_remote_proto::Stream,
}

/// A program of a [`PortsSession`] listening: `perl`, a child of the
/// session's `sh`, so the tree is followed below the program it started.
pub struct Listener {
    pub port: u16,
    pub id: fe_remote_proto::ProcId,
    /// The `sh` the session started.
    pub pid: u32,
    _stdout: fe_remote_proto::Stream,
}

/// Binds `$ARGV[0]` at a port the system picks, says which, and stays.
const LISTEN: &str = "use IO::Socket::IP; $| = 1; \
    my $s = IO::Socket::IP->new(Listen => 5, LocalHost => $ARGV[0], LocalPort => 0) \
    or die \"can't listen: $@\"; print $s->sockport, qq(\\n); sleep 1 while 1";

impl PortsSession {
    /// A session, its watch started: the first report, of a session with
    /// no programs, is empty.
    pub fn start() -> PortsSession {
        use fe_remote_proto::{Config as MuxConfig, Mux, PortsOp, chan};
        let (client, server) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
        let server = crate::socket_link(server).expect("the server's link");
        std::thread::spawn(move || crate::serve(server, crate::Config::default()));
        let config = MuxConfig {
            heartbeat: None,
            ..MuxConfig::default()
        };
        let link = crate::socket_link(client).expect("the client's link");
        let (client, _) = Mux::client(link, config, fe_remote_proto::testing::location(), None)
            .expect("the handshake");
        let reports = (client.request(chan::PORTS, &PortsOp::Watch)).expect("the watch");
        let mut session = PortsSession { client, reports };
        assert_eq!(
            session.next_report(),
            [],
            "assertion: a session with no programs listens on nothing"
        );
        session
    }

    /// The next report: the whole set, as it changed.
    pub fn next_report(&mut self) -> Vec<fe_remote_proto::Listening> {
        match self.reports.recv() {
            Some(fe_remote_proto::Event::Data(body)) => {
                self.reports.decode(&body).expect("a report")
            }
            other => panic!("the watch got {other:?}"),
        }
    }

    /// Reports until one holds `port`: that one.
    pub fn until_listed(&mut self, port: u16) -> Vec<fe_remote_proto::Listening> {
        loop {
            let report = self.next_report();
            if report.iter().any(|l| l.port == port) {
                return report;
            }
        }
    }

    /// Starts `perl` listening on `addr` under `sh` in the session.
    pub fn listen(&self, addr: &str) -> Listener {
        use fe_remote_proto::{
            ControlOp, Event, OpenTarget, Opened, ProcOpen, ProcStarted, ProcStderr, ProcStdio,
            Status, chan,
        };
        let open = ProcOpen {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "perl -e \"$1\" \"$2\" & wait".into(),
                "sh".into(),
                LISTEN.into(),
                addr.into(),
            ],
            env: Vec::new(),
            cwd: "/".into(),
            stdio: ProcStdio {
                stdin: false,
                stdout: true,
                stderr: ProcStderr::Stdout,
            },
            resumable: false,
        };
        let mut reply = (self.client)
            .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Process(open)))
            .expect("the Open");
        let opened: Opened = match reply.recv() {
            Some(Event::Data(body)) => reply.decode(&body).expect("Opened"),
            other => panic!("the Open got {other:?}"),
        };
        assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
        let mut stdout = self
            .client
            .stream(opened.chan)
            .expect("the program's channel");
        let started: ProcStarted = match stdout.recv() {
            Some(Event::Data(body)) => stdout.decode(&body).expect("ProcStarted"),
            other => panic!("the program's channel began with {other:?}"),
        };
        let mut said = Vec::new();
        while !said.contains(&b'\n') {
            match stdout.recv() {
                Some(Event::Data(bytes)) => said.extend(bytes),
                other => panic!("perl said {said:?}, then {other:?}"),
            }
        }
        let said = String::from_utf8_lossy(&said);
        let port = said
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("perl said {said:?}"));
        Listener {
            port,
            id: started.id,
            pid: started.pid,
            _stdout: stdout,
        }
    }

    /// Kills `listener`'s group, and reaps it.
    pub fn stop(&self, listener: &Listener) {
        use fe_remote_proto::{Event, ProcessOp, chan};
        let mut reply = (self.client)
            .request(chan::PROCESS, &ProcessOp::Kill(listener.id))
            .expect("the Kill");
        while let Some(Event::Data(_)) = reply.recv() {}
    }
}

/// What tests/port_detect_linux.rs and tests/port_detect_macos.rs each
/// check of their host's way of finding listeners: the same behaviours, so
/// written once.
pub mod port_checks {
    use super::PortsSession;
    use fe_remote_proto::Bind;
    use std::net::TcpListener;

    pub fn a_loopback_listener_in_a_child_is_reported() {
        let mut session = PortsSession::start();
        let listener = session.listen("127.0.0.1");
        let report = session.until_listed(listener.port);
        let found = report.iter().find(|l| l.port == listener.port).unwrap();
        assert_eq!(found.bind, Bind::Loopback);
        assert_ne!(
            found.pid, listener.pid,
            "assertion: perl, below the sh, holds it"
        );
        assert_eq!(found.process.as_deref(), Some("perl"));
    }

    pub fn an_ipv6_loopback_listener_is_reported() {
        let mut session = PortsSession::start();
        let listener = session.listen("::1");
        let report = session.until_listed(listener.port);
        let found = report.iter().find(|l| l.port == listener.port).unwrap();
        assert_eq!(found.bind, Bind::Loopback);
    }

    pub fn a_wildcard_listener_is_reported() {
        let mut session = PortsSession::start();
        let listener = session.listen("0.0.0.0");
        let report = session.until_listed(listener.port);
        let found = report.iter().find(|l| l.port == listener.port).unwrap();
        assert_eq!(found.bind, Bind::Wildcard);
    }

    pub fn a_listener_outside_the_sessions_tree_isnt_reported_and_a_closed_one_goes() {
        let mut session = PortsSession::start();
        // This process serves the session, but isn't one of its programs.
        let outside = TcpListener::bind("127.0.0.1:0").unwrap();
        let outside = outside.local_addr().unwrap().port();
        let listener = session.listen("127.0.0.1");
        let report = session.until_listed(listener.port);
        assert!(
            report.iter().all(|l| l.port != outside),
            "assertion: {report:?}"
        );
        session.stop(&listener);
        // The next look finds it gone.
        assert_eq!(session.next_report(), []);
    }
}
