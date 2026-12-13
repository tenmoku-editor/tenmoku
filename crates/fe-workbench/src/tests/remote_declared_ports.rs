//! The ports a task or a launch configuration declares (`ports = [...]`),
//! in a remote window over a daemon in this process: each is forwarded as
//! the host reports it, at the local port it asks for, with
//! `remote.auto_forward` off.

use std::{
    collections::BTreeMap,
    net::TcpListener,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use fe_config::remote_settings::PortForward;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::Map;

use super::{
    free_port, panel,
    remote_window::{Daemon, HOST_ROOT, Served, app, draw, neon, window_on},
    settings_file,
};
use crate::{
    Workbench,
    launch_defs::{AdapterRef, Cwd, LaunchConfig, PreLaunch, Request, Source as ConfigSource},
    remote_window::{RemoteLink, link_of},
    task_defs::{Source, Task, TaskCommand},
};

/// How long a port may take to be forwarded: far past a passing run.
const WAIT: Duration = Duration::from_secs(60);

/// A free port far below the ones the system hands out. The host is this
/// machine here, so a forward asking for a port its program holds moves to
/// the next free one: a local port asked for by number has to be out of
/// that one's way.
fn far_port() -> u16 {
    let start = 21_000 + u16::try_from(std::process::id() % 4_000).unwrap();
    (start..start + 1_000)
        .find(|&port| TcpListener::bind(("127.0.0.1", port)).is_ok())
        .expect("a free port")
}

/// A shell line that listens on `port` of the host. It ends by itself.
fn listens_on(port: u16) -> String {
    format!(
        "perl -MIO::Socket::IP -e 'my $s = IO::Socket::IP->new(Listen => 5, \
         LocalHost => q(127.0.0.1), LocalPort => {port}) or die; sleep 120'"
    )
}

/// A task running `line`, which declares `ports`. A detected one, which runs
/// without asking for consent.
fn task(label: &str, line: String, ports: Vec<PortForward>) -> Task {
    Task {
        label: label.to_owned(),
        command: TaskCommand::Shell(line),
        cwd: PathBuf::from("/"),
        env: BTreeMap::new(),
        group: None,
        default: false,
        source: Source::Cargo,
        problem_matcher: None,
        ports,
    }
}

/// A remote window on a daemon, trusted, with `remote.auto_forward` off.
struct Remote {
    workbench: Entity<Workbench>,
    link: Entity<RemoteLink>,
    cx: VisualTestContext,
    _daemon: Daemon,
    _served: Served,
    _settings: tempfile::TempDir,
}

fn remote(cx: &mut TestAppContext) -> Remote {
    super::trust_remote_roots_for_test();
    let served = Served::new(&[("a.txt", "\n")]);
    let settings = tempfile::tempdir().unwrap();
    settings_file(settings.path(), "[remote]\nauto_forward = \"off\"\n", cx);
    app(cx);
    let daemon = cx.update(|cx| served.dial_daemon(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    // The test's thread runs background work: the tree's repository poll
    // would wait on the host.
    panel(&workbench, &mut vcx).update(&mut vcx, |panel, _| panel.stop_polling_repository());
    workbench.update(&mut vcx, |workbench, cx| workbench.set_root_trust(true, cx));
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = vcx.update(|_, cx| link_of(&host, cx)).unwrap();
    Remote {
        workbench,
        link,
        cx: vcx,
        _daemon: daemon,
        _served: served,
        _settings: settings,
    }
}

impl Remote {
    fn run(&mut self, task: Task) {
        let workbench = self.workbench.clone();
        self.cx.update(|window, cx| {
            workbench.update(cx, |workbench, cx| workbench.run_task(task, window, cx));
        });
        draw(&mut self.cx);
    }

    /// The host ports forwarded, with where each listens here.
    fn forwards(&mut self) -> Vec<(u16, u16)> {
        self.link.read_with(&self.cx, |link, _| {
            (link.forwards().expect("connected").iter())
                .map(|forward| (forward.host_port, forward.local.port()))
                .collect()
        })
    }

    /// Waits until `count` ports are forwarded: those, by host port.
    fn forwarded(&mut self, count: usize) -> Vec<(u16, u16)> {
        let until = Instant::now() + WAIT;
        loop {
            let mut forwards = self.forwards();
            if forwards.len() >= count {
                forwards.sort_unstable();
                return forwards;
            }
            assert!(
                Instant::now() < until,
                "assertion: {count} ports are forwarded: {forwards:?}"
            );
            thread::sleep(Duration::from_millis(50));
            draw(&mut self.cx);
        }
    }
}

#[gpui::test]
fn a_tasks_declared_ports_are_forwarded_as_they_appear(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let (undeclared, same, mapped, local) = (free_port(), free_port(), free_port(), far_port());
    // Listening first, and never forwarded: auto_forward is off.
    s.run(task("other", listens_on(undeclared), Vec::new()));
    s.run(task(
        "same",
        listens_on(same),
        vec![PortForward::Same(same)],
    ));
    let ports = vec![PortForward::Mapped(format!("{mapped}:{local}"))];
    s.run(task("mapped", listens_on(mapped), ports));
    let forwards = s.forwarded(2);
    let mut hosts: Vec<u16> = forwards.iter().map(|&(host, _)| host).collect();
    let mut declared = [same, mapped];
    declared.sort_unstable();
    hosts.sort_unstable();
    assert_eq!(
        hosts, declared,
        "assertion: the declared ports and no other"
    );
    assert!(
        forwards.contains(&(mapped, local)),
        "assertion: {mapped} is forwarded at {local}: {forwards:?}"
    );
}

/// A configuration declaring `ports`, a detected one, which starts without
/// asking for consent, after `pre_launch`.
fn config(ports: Vec<PortForward>, pre_launch: Option<PreLaunch>) -> LaunchConfig {
    LaunchConfig {
        name: "server".to_owned(),
        source: ConfigSource::Detected,
        adapter: AdapterRef::Named {
            written: "no-such-adapter".to_owned(),
            name: None,
        },
        request: Request::Launch,
        program: None,
        args: Vec::new(),
        cwd: Cwd::At(PathBuf::from("/")),
        env: BTreeMap::new(),
        stop_on_entry: false,
        pre_launch,
        console: None,
        adapter_args: Map::new(),
        ports,
        blockers: Vec::new(),
    }
}

/// The rest of what these tests do with the window.
impl Remote {
    fn debug(&mut self, config: LaunchConfig, tasks: Vec<Task>) {
        let workbench = self.workbench.clone();
        self.cx.update(|window, cx| {
            workbench.update(cx, |workbench, cx| {
                workbench.start_debug_configuration(config, tasks, window, cx)
            })
        });
        draw(&mut self.cx);
    }

    /// Runs a listener on `port` that declares nothing, then one declaring
    /// its own: once that one's forwarded, the host has reported both.
    fn listen_and_mark(&mut self, port: u16) -> u16 {
        self.run(task("undeclared", listens_on(port), Vec::new()));
        let marker = free_port();
        let ports = vec![PortForward::Same(marker)];
        self.run(task("marker", listens_on(marker), ports));
        marker
    }

    fn runs_under_way(&mut self) -> bool {
        let runs = (self.workbench).read_with(&self.cx, |w, _| w.runs().clone());
        runs.read_with(&self.cx, |runs, _| {
            runs.list().any(|run| run.status.is_running())
        })
    }

    /// The host ports forwarded.
    fn forwarded_hosts(&mut self, count: usize) -> Vec<u16> {
        (self.forwarded(count).into_iter())
            .map(|(host, _)| host)
            .collect()
    }
}

#[gpui::test]
fn a_launch_configurations_declared_ports_are_forwarded_as_they_appear(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let (port, local) = (free_port(), far_port() + 1_000);
    // Its program is its pre-launch task, which keeps the start under way.
    let ports = vec![PortForward::Mapped(format!("{port}:{local}"))];
    let pre_launch = Some(PreLaunch::Task("program".to_owned()));
    let program = task("program", listens_on(port), Vec::new());
    s.debug(config(ports, pre_launch), vec![program]);
    assert_eq!(s.forwarded(1), [(port, local)]);
}

#[gpui::test]
fn a_launch_that_fails_leaves_no_port_declared(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let port = free_port();
    s.debug(config(vec![PortForward::Same(port)], None), Vec::new());
    let marker = s.listen_and_mark(port);
    assert_eq!(s.forwarded_hosts(1), [marker]);
}

#[gpui::test]
fn a_task_that_has_ended_leaves_no_port_declared(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let port = free_port();
    let ports = vec![PortForward::Same(port)];
    s.run(task("server", "true".to_owned(), ports));
    // Its exit comes from the host.
    let until = Instant::now() + WAIT;
    while s.runs_under_way() {
        assert!(Instant::now() < until, "assertion: the task ends");
        thread::sleep(Duration::from_millis(50));
        draw(&mut s.cx);
    }
    let marker = s.listen_and_mark(port);
    assert_eq!(s.forwarded_hosts(1), [marker]);
}
