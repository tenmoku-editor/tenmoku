//! Detected ports in a remote window (D § 8; design § 6): a port's first
//! appearance in the host's reports is offered in a toast, forwarded at
//! once, or left alone, as `remote.auto_forward` says, and one a run or task
//! configuration declares is forwarded whatever it says. The reports come
//! straight from each test, and the forwards go to a stand-in that moves
//! each port up by one, as a local port in use would.

use std::{
    io,
    net::SocketAddr,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use fe_remote_proto::{Bind, Listening};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

use super::{draw, open, settings_file, toasts};
use crate::{
    Launch, Workbench,
    remote_ports::{self, RemotePorts},
};

/// A window offering the ports the test reports, with `settings` as the
/// user's.
struct Offered<'a> {
    workbench: Entity<Workbench>,
    ports: Entity<RemotePorts>,
    report: async_channel::Sender<Vec<Listening>>,
    /// The host ports forwarded.
    forwarded: Arc<Mutex<Vec<u16>>>,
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
    let forward = Arc::new(move |port: u16| -> io::Result<SocketAddr> {
        recorded.lock().unwrap().push(port);
        match fails {
            true => Err(io::Error::new(io::ErrorKind::AddrInUse, "no free port")),
            false => Ok(SocketAddr::from(([127, 0, 0, 1], port + 1))),
        }
    });
    let (report, reports) = async_channel::unbounded();
    let weak = workbench.downgrade();
    let ports =
        cx.update(|_, cx| cx.new(|cx| RemotePorts::new("neon".into(), weak, reports, forward, cx)));
    Offered {
        workbench,
        ports,
        report,
        forwarded,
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

    /// A run or task configuration declares `port`.
    fn declare(&mut self, port: u16) {
        self.ports
            .update(self.cx, |ports, cx| ports.declare([port], cx));
        draw(self.cx);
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
    let reports = remote_ports::reports(subscription).unwrap();
    drop(reports);
    // A bound, not a wait for timing: the source goes at once.
    assert_eq!(
        source_dropped.recv_timeout(Duration::from_secs(30)),
        Ok(()),
        "assertion: the subscription's source is dropped"
    );
}
