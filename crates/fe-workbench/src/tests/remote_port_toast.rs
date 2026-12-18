//! Detected ports in a remote window (D § 8; design § 6): a port's first
//! appearance in the host's reports is offered in a toast, forwarded at
//! once, or left alone, as `remote.auto_forward` says, and one a run or task
//! configuration declares is forwarded whatever it says. The reports come
//! straight from each test, and the forwards go to a stand-in that moves
//! each port up by one, as a local port in use would. [`wiring`]'s tests are
//! a remote window's own, over a daemon in this process.

use std::{
    io,
    net::SocketAddr,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use fe_remote_proto::{Bind, Listening};
use gpui::{AppContext as _, Entity, Subscription, TestAppContext, VisualTestContext};

use super::{draw, open, settings_file, toasts};
use crate::{
    Launch, Workbench,
    remote_ports::{self, Done, Ledger, RemotePorts},
};

/// A window offering the ports the test reports, with `settings` as the
/// user's.
struct Offered<'a> {
    workbench: Entity<Workbench>,
    ports: Entity<RemotePorts>,
    report: async_channel::Sender<Vec<Listening>>,
    /// The host ports forwarded.
    forwarded: Arc<Mutex<Vec<u16>>>,
    /// The host ports whose forwards were stopped.
    stopped: Arc<Mutex<Vec<u16>>>,
    /// The runs declaring ports, each until it's taken.
    runs: Vec<Option<Subscription>>,
    cx: &'a mut VisualTestContext,
    _settings: tempfile::TempDir,
}

fn offered<'a>(settings: &str, fails: bool, cx: &'a mut TestAppContext) -> Offered<'a> {
    let dir = tempfile::tempdir().unwrap();
    settings_file(dir.path(), settings, cx);
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = open(cx, launch);
    let forwarded: Arc<Mutex<Vec<u16>>> = Arc::default();
    let recorded = forwarded.clone();
    let forward = Arc::new(move |port: u16, _: u16| -> io::Result<SocketAddr> {
        recorded.lock().unwrap().push(port);
        match fails {
            true => Err(io::Error::new(io::ErrorKind::AddrInUse, "no free port")),
            false => Ok(SocketAddr::from(([127, 0, 0, 1], port + 1))),
        }
    });
    let (report, reports) = async_channel::unbounded();
    let weak = workbench.downgrade();
    let stopped: Arc<Mutex<Vec<u16>>> = Arc::default();
    let stops = stopped.clone();
    let stop = Arc::new(move |port: u16| stops.lock().unwrap().push(port));
    let ports = cx.update(|_, cx| {
        cx.new(|cx| RemotePorts::new("neon".into(), weak, reports, forward, stop, cx))
    });
    Offered {
        workbench,
        ports,
        report,
        forwarded,
        stopped,
        runs: Vec::new(),
        cx,
        _settings: dir,
    }
}

impl Offered<'_> {
    /// The host's set is now `ports`.
    fn report(&mut self, ports: &[u16]) {
        let report = (ports.iter())
            .map(|&port| Listening {
                port,
                bind: Bind::Loopback,
                pid: 4242,
                process: Some("node".into()),
            })
            .collect();
        self.report.send_blocking(report).unwrap();
        draw(self.cx);
    }

    fn toasts(&mut self) -> Vec<String> {
        toasts(&self.workbench, self.cx)
    }

    /// The buttons of the newest toast.
    fn buttons(&mut self) -> Vec<String> {
        self.with_choices(|choices| choices.titles().to_vec())
    }

    /// Clicks the newest toast's button `choice`.
    fn choose(&mut self, choice: usize) {
        self.with_choices(|choices| choices.choose(choice));
        draw(self.cx);
    }

    fn with_choices<R>(&mut self, f: impl FnOnce(&crate::workbench::toast::Choices) -> R) -> R {
        let layer = self.workbench.read_with(self.cx, |w, _| w.toasts().clone());
        layer.read_with(self.cx, |layer, _| {
            let newest = layer.queue().newest().expect("a toast");
            f(newest.toast.choices.as_ref().expect("buttons"))
        })
    }

    /// A run or task configuration declares `port`: the run's place in
    /// [`Self::runs`].
    fn declare(&mut self, port: u16) -> usize {
        let run = (self.ports).update(self.cx, |ports, cx| {
            ports.declare("dev", [(port, port)], cx)
        });
        self.runs.push(Some(run));
        draw(self.cx);
        self.runs.len() - 1
    }

    fn end(&mut self, run: usize) {
        self.runs[run] = None;
        draw(self.cx);
    }

    fn stopped(&self) -> Vec<u16> {
        self.stopped.lock().unwrap().clone()
    }

    /// The host ports forwarded, by port: each forward runs on its own.
    fn forwarded(&self) -> Vec<u16> {
        let mut forwarded = self.forwarded.lock().unwrap().clone();
        forwarded.sort_unstable();
        forwarded
    }
}

#[gpui::test]
fn a_first_appearance_asks_with_open_in_browser_and_forward(cx: &mut TestAppContext) {
    let mut s = offered("", false, cx);
    s.report(&[5173]);
    assert_eq!(s.toasts(), ["Port 5173 is listening on neon"]);
    assert_eq!(s.buttons(), ["Open in Browser", "Forward"]);
    // Seen already: still the one toast, and nothing forwarded unasked.
    s.report(&[5173]);
    s.report(&[]);
    s.report(&[5173]);
    assert_eq!(s.toasts().len(), 1);
    assert_eq!(s.forwarded(), Vec::<u16>::new());
}

#[gpui::test]
fn open_in_browser_forwards_and_then_opens_the_local_port(cx: &mut TestAppContext) {
    let mut s = offered("", false, cx);
    s.report(&[5173]);
    s.choose(0);
    assert_eq!(s.forwarded(), [5173]);
    assert_eq!(s.cx.opened_url().as_deref(), Some("http://localhost:5174"));
}

#[gpui::test]
fn forward_forwards_and_opens_nothing(cx: &mut TestAppContext) {
    let mut s = offered("", false, cx);
    s.report(&[5173]);
    s.choose(1);
    assert_eq!(s.forwarded(), [5173]);
    assert_eq!(s.cx.opened_url(), None);
}

#[gpui::test]
fn auto_forward_forward_forwards_without_asking(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"forward\"\n", false, cx);
    s.report(&[5173, 8080]);
    assert_eq!(s.forwarded(), [5173, 8080]);
    assert_eq!(s.toasts(), Vec::<String>::new());
}

#[gpui::test]
fn auto_forward_off_stays_silent(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    s.report(&[5173]);
    assert_eq!(s.forwarded(), Vec::<u16>::new());
    assert_eq!(s.toasts(), Vec::<String>::new());
}

#[gpui::test]
fn a_declared_port_is_forwarded_when_it_appears_whatever_auto_forward_says(
    cx: &mut TestAppContext,
) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    s.declare(3000);
    s.report(&[5173]);
    assert_eq!(s.forwarded(), Vec::<u16>::new());
    s.report(&[3000, 5173]);
    assert_eq!(s.forwarded(), [3000]);
    assert_eq!(s.toasts(), Vec::<String>::new());
}

#[gpui::test]
fn a_forward_that_fails_says_why(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"forward\"\n", true, cx);
    s.report(&[5173]);
    assert_eq!(s.toasts(), ["Couldn't forward port 5173"]);
}

#[gpui::test]
fn a_declared_port_seen_before_is_forwarded_when_it_appears_again(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    s.report(&[3000]);
    s.report(&[]);
    s.declare(3000);
    assert_eq!(s.forwarded(), Vec::<u16>::new());
    s.report(&[3000]);
    assert_eq!(s.forwarded(), [3000]);
}

#[gpui::test]
fn a_declared_port_already_listening_is_forwarded_as_it_is_declared(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    s.report(&[3000]);
    s.declare(3000);
    assert_eq!(s.forwarded(), [3000]);
}

#[gpui::test]
fn a_declared_port_is_forwarded_once_however_often_it_appears(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    s.declare(3000);
    s.report(&[3000]);
    s.report(&[]);
    s.report(&[3000]);
    s.declare(3000);
    assert_eq!(s.forwarded(), [3000]);
}

#[gpui::test]
fn a_port_appearing_after_its_run_ended_is_not_forwarded(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    let run = s.declare(3000);
    s.end(run);
    s.report(&[3000]);
    assert_eq!(s.forwarded(), Vec::<u16>::new());
}

#[gpui::test]
fn a_forward_stops_with_the_last_run_declaring_its_port(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    let (first, second) = (s.declare(3000), s.declare(3000));
    s.report(&[3000]);
    s.end(first);
    assert_eq!(s.stopped(), Vec::<u16>::new());
    s.end(second);
    assert_eq!(s.stopped(), [3000]);
    // Another program's, later: nothing declares it.
    s.report(&[]);
    s.report(&[3000]);
    assert_eq!(s.forwarded(), [3000]);
}

#[gpui::test]
fn a_forward_asked_for_in_the_toast_outlasts_the_run(cx: &mut TestAppContext) {
    let mut s = offered("", false, cx);
    s.report(&[3000]);
    let run = s.declare(3000);
    s.choose(1);
    s.end(run);
    assert_eq!(s.stopped(), Vec::<u16>::new());
}

#[gpui::test]
fn a_remote_ports_entry_that_bound_later_outlasts_a_run_declaring_it(cx: &mut TestAppContext) {
    let mut s = offered("[remote]\nauto_forward = \"off\"\n", false, cx);
    // Named by `remote.ports`, though it couldn't be bound as it connected.
    s.ports
        .update(s.cx, |ports, _| ports.configure([(3000, 3000)]));
    let run = s.declare(3000);
    s.report(&[3000]);
    s.end(run);
    assert_eq!(s.forwarded(), [3000]);
    assert_eq!(s.stopped(), Vec::<u16>::new());
}

#[test]
fn a_failure_after_its_run_ended_leaves_the_next_runs_forward_to_be_made() {
    let mut ledger = Ledger::default();
    let a = ledger.want(3000, 3000, true, false).unwrap();
    assert!(!ledger.give_up(3000), "in flight: stopped as it lands");
    assert_eq!(ledger.want(3000, 3000, true, false), None, "one at a time");
    let Done::Replace {
        stop: false,
        start: b,
    } = ledger.done(a, false)
    else {
        panic!("assertion: the second run's forward is made");
    };
    assert_eq!(ledger.done(b, true), Done::Nothing);
    // Still the second run's to stop.
    assert!(ledger.give_up(3000));
}

#[test]
fn a_forward_made_after_its_run_ended_is_stopped() {
    let mut ledger = Ledger::default();
    let a = ledger.want(3000, 3000, true, false).unwrap();
    assert!(!ledger.give_up(3000));
    assert_eq!(ledger.done(a, true), Done::Stop);
    assert!(!ledger.is_wanted(3000));
}

#[test]
fn a_late_forward_stands_in_for_a_newer_one_only_at_the_same_local_port() {
    let mut ledger = Ledger::default();
    let a = ledger.want(3000, 3000, true, false).unwrap();
    ledger.give_up(3000);
    ledger.want(3000, 4000, true, false);
    let Done::Replace {
        stop: true,
        start: b,
    } = ledger.done(a, true)
    else {
        panic!("assertion: the old local port is let go of");
    };
    assert_eq!((b.port, b.local), (3000, 4000));
    assert_eq!(ledger.done(b, true), Done::Nothing);

    let mut ledger = Ledger::default();
    let a = ledger.want(3000, 3000, true, false).unwrap();
    ledger.give_up(3000);
    ledger.want(3000, 3000, true, false);
    assert_eq!(ledger.done(a, true), Done::Nothing);
    assert!(ledger.give_up(3000), "and it's the newer run's to stop");
}

#[test]
fn a_want_that_fails_is_forgotten_and_opens_once_made() {
    let mut ledger = Ledger::default();
    let a = ledger.want(3000, 3000, false, false).unwrap();
    // Asked to open while it's in flight: opened as it lands.
    assert_eq!(ledger.want(3000, 3000, false, true), None);
    assert_eq!(ledger.done(a, true), Done::Open);
    let again = ledger.want(3000, 3000, false, true).unwrap();
    assert_eq!(ledger.done(again, false), Done::Failed);
    assert!(!ledger.is_wanted(3000));
}

/// Says when it's dropped.
struct Dropped(mpsc::Sender<()>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.send(()).ok();
    }
}

#[test]
fn dropping_the_reports_lets_go_of_a_quiet_subscription() {
    // Nothing is ever reported.
    let (_quiet, items) = mpsc::channel();
    let (dropped, source_dropped) = mpsc::channel();
    let subscription = fe_host::Subscription::new(items, Dropped(dropped));
    let reports = remote_ports::reports(move || Ok(subscription)).unwrap();
    drop(reports);
    // A bound, not a wait for timing: the source goes at once.
    assert_eq!(
        source_dropped.recv_timeout(Duration::from_secs(30)),
        Ok(()),
        "assertion: the subscription's source is dropped"
    );
}

/// A remote window's connection forwards `remote.ports` and offers what the
/// session's programs listen on, over [`Served::dial_daemon`]: the host is
/// this machine, so what listens there is this machine's.
#[cfg(unix)]
mod wiring {
    use std::{
        io::{BufRead as _, BufReader, Read as _, Write as _},
        net::{TcpListener, TcpStream},
        path::Path,
        thread,
        time::{Duration, Instant},
    };

    use fe_host::{Pipe, ProcSpec, ProcStdio, ProcessIo};
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::super::{
        free_port, panel,
        remote_window::{Daemon, HOST_ROOT, Served, app, choose, draw, neon, window_on},
        settings_file, toasts,
    };
    use crate::{
        PillAction, PillState, Workbench,
        remote_window::{RemoteLink, link_of},
    };

    /// How long a toast or a lost link may take: far past a passing run.
    const WAIT: Duration = Duration::from_secs(60);

    /// A listener on this machine that echoes, outside the session, and its
    /// port.
    fn echo() -> u16 {
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = echo.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in echo.incoming() {
                let Ok(mut stream) = stream else { return };
                thread::spawn(move || {
                    let mut bytes = [0; 2];
                    if stream.read_exact(&mut bytes).is_ok() {
                        stream.write_all(&bytes).ok();
                    }
                });
            }
        });
        port
    }

    fn echoes(local: std::net::SocketAddr) -> bool {
        let mut stream = TcpStream::connect(local).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.write_all(b"hi").unwrap();
        let mut back = [0; 2];
        stream.read_exact(&mut back).is_ok() && back == *b"hi"
    }

    /// A program of the window's session listening on the host, on `port` or
    /// on any: its port. It ends by itself if it isn't killed.
    fn listen(
        workbench: &Entity<Workbench>,
        port: u16,
        cx: &mut VisualTestContext,
    ) -> (ProcessIo, u16) {
        let script = "use IO::Socket::IP; $| = 1; \
            my $s = IO::Socket::IP->new(Listen => 5, LocalHost => '127.0.0.1', \
            LocalPort => $ARGV[0]) or die; print $s->sockport, qq(\\n); sleep 120";
        let hosts = workbench.read_with(cx, |workbench, _| workbench.hosts.clone());
        let mut program = hosts
            .process
            .spawn(ProcSpec {
                program: "perl".into(),
                args: vec!["-e".into(), script.into(), port.to_string().into()],
                env: Vec::new(),
                cwd: "/".into(),
                stdio: ProcStdio {
                    stdout: Pipe::Piped,
                    ..ProcStdio::default()
                },
            })
            .unwrap();
        let mut said = String::new();
        BufReader::new(program.stdout.take().unwrap())
            .read_line(&mut said)
            .unwrap();
        (program, said.trim().parse().unwrap())
    }

    fn offer(port: u16) -> String {
        format!("Port {port} is listening on neon")
    }

    /// Waits for the host's next looks to offer `port`.
    fn offered(workbench: &Entity<Workbench>, port: u16, cx: &mut VisualTestContext) {
        let until = Instant::now() + WAIT;
        while !toasts(workbench, cx).contains(&offer(port)) {
            assert!(
                Instant::now() < until,
                "assertion: port {port} is offered: {:?}",
                toasts(workbench, cx)
            );
            thread::sleep(Duration::from_millis(50));
            draw(cx);
        }
    }

    /// The host ports the link forwards, with where each listens here.
    fn forwards(link: &Entity<RemoteLink>, cx: &mut VisualTestContext) -> Option<Vec<(u16, u16)>> {
        link.read_with(cx, |link, _| {
            let forwards = link.forwards()?;
            Some(
                (forwards.iter())
                    .map(|forward| (forward.host_port, forward.local.port()))
                    .collect(),
            )
        })
    }

    fn connected(link: &Entity<RemoteLink>, cx: &mut VisualTestContext) -> bool {
        let state = link.read_with(cx, |link, _| link.pill_state());
        matches!(state, PillState::Connected { .. })
    }

    /// Cuts the link and lets the window see it, then lets its first attempt
    /// resume the session.
    fn drop_and_resume(daemon: &Daemon, link: &Entity<RemoteLink>, cx: &mut VisualTestContext) {
        let conn = link.read_with(cx, |link, _| link.conn()).unwrap();
        let connection = conn.current().unwrap();
        daemon.cut();
        let until = Instant::now() + WAIT;
        while connection.mux().lost().is_none() && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        draw(cx);
        assert!(!connected(link, cx), "the link was lost");
        cx.executor().advance_clock(Duration::from_secs(1));
        draw(cx);
        assert!(connected(link, cx), "resumed");
    }

    #[gpui::test]
    fn a_connection_forwards_remote_ports_and_offers_the_sessions_listeners(
        cx: &mut TestAppContext,
    ) {
        let served = Served::new(&[("a.txt", "\n")]);
        // One entry reaching a listener outside the session, one a program
        // of it listens on.
        let (outside, inside) = (echo(), free_port());
        let (local, inside_local) = (free_port(), free_port());
        let dir = tempfile::tempdir().unwrap();
        let settings =
            format!("[remote]\nports = [\"{outside}:{local}\", \"{inside}:{inside_local}\"]\n");
        settings_file(dir.path(), &settings, cx);
        app(cx);
        let daemon = cx.update(|cx| served.dial_daemon(cx));
        let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
        let cx = &mut vcx;
        // The test's thread runs background work: the tree's repository poll
        // would wait on a link that's down.
        panel(&workbench, cx).update(cx, |panel, _| panel.stop_polling_repository());
        let host = fe_host::HostId::ssh("neon").unwrap();
        let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
        // Another test may take a declared local port between `free_port`
        // and the forward's bind, and the forward moves up to the next free
        // one: pin the host ports, and read where each listens here.
        let declared = vec![outside, inside];
        let hosts = |link: &Entity<RemoteLink>, cx: &mut VisualTestContext| {
            forwards(link, cx).map(|all| all.iter().map(|(host, _)| *host).collect::<Vec<_>>())
        };
        let local_of = |link: &Entity<RemoteLink>, cx: &mut VisualTestContext| {
            let all = forwards(link, cx).expect("forwarding");
            all.iter().find(|(host, _)| *host == outside).unwrap().1
        };
        assert_eq!(hosts(&link, cx).as_ref(), Some(&declared));
        let local = local_of(&link, cx);
        assert!(echoes(([127, 0, 0, 1], local).into()));

        // A port `remote.ports` forwards isn't offered; another is.
        let (mut first, _) = listen(&workbench, inside, cx);
        let (mut second, port) = listen(&workbench, 0, cx);
        offered(&workbench, port, cx);
        assert!(!toasts(&workbench, cx).contains(&offer(inside)));

        // A lost link: the next connection does both.
        drop_and_resume(&daemon, &link, cx);
        assert_eq!(hosts(&link, cx).as_ref(), Some(&declared));
        let local = local_of(&link, cx);
        assert!(echoes(([127, 0, 0, 1], local).into()));
        let (mut third, port) = listen(&workbench, 0, cx);
        offered(&workbench, port, cx);

        // Disconnected, both go; Reconnect makes them again.
        choose(&workbench, PillAction::Disconnect, cx);
        assert_eq!(hosts(&link, cx), None);
        assert!(
            TcpStream::connect(("127.0.0.1", local)).is_err(),
            "assertion: nothing listens once disconnected"
        );
        choose(&workbench, PillAction::Reconnect, cx);
        assert!(connected(&link, cx));
        assert_eq!(hosts(&link, cx).as_ref(), Some(&declared));
        let local = local_of(&link, cx);
        assert!(echoes(([127, 0, 0, 1], local).into()));
        let (mut fourth, port) = listen(&workbench, 0, cx);
        offered(&workbench, port, cx);

        for program in [&mut first, &mut second, &mut third, &mut fourth] {
            program.kill.kill();
        }
    }

    #[gpui::test]
    fn the_toasts_move_to_the_next_window_as_the_first_closes(cx: &mut TestAppContext) {
        let served = Served::new(&[("a/x.txt", "\n"), ("b/y.txt", "\n")]);
        app(cx);
        cx.update(|cx| served.dial(cx));
        let (_, mut first_cx) = window_on(&neon(&Path::new(HOST_ROOT).join("a")), cx);
        let (second, mut vcx) = window_on(&neon(&Path::new(HOST_ROOT).join("b")), cx);
        first_cx.update(|window, _| window.remove_window());
        let cx = &mut vcx;
        draw(cx);
        let (program, port) = listen(&second, 0, cx);
        offered(&second, port, cx);
        program.kill.kill();
    }
}
