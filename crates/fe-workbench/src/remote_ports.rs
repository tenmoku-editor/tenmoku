//! Detected ports in a remote window (D § 8, "Detected"; design § 6): the
//! host reports the ports its session's programs listen on, every 2 s
//! (`RemoteHost::listening_ports`), and each port's first appearance is
//! offered here.
//!
//! What happens to it is `remote.auto_forward`'s, read as it appears:
//!
//! - `notify`, the default: a toast says "Port 5173 is listening on neon",
//!   with **Open in Browser**, which forwards the port and then opens
//!   `http://localhost:<local>` at the local port it got, and **Forward**.
//! - `forward`: it's forwarded at once, with nothing asked.
//! - `off`: nothing.
//!
//! A port a run or task configuration declares ([`RemotePorts::declare`])
//! is forwarded as it appears, or at once if it's listening already,
//! whatever the setting says, and whether or not it was seen before, for as
//! long as the run lasts: once no run declares it, a forward made for that
//! alone stops, unless the setting is `forward`. A port is offered once: one that closes and listens again isn't offered again,
//! nor is one the window forwarded. A port is forwarded once, unless the
//! forward fails, which says why in an error toast.
//!
//! The Ports tab ([`crate::ports_panel`]) lists the forwards and the ports
//! heard of ([`RemotePorts::rows`]), forwards a port the user names
//! ([`RemotePorts::add`]) and stops one ([`RemotePorts::stop_forwarding`]).
//! A change to either is told to observers.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use fe_config::remote_settings::AutoForward;
use fe_remote_proto::Listening;
use gpui::{App, AppContext as _, Context, Subscription, Task, WeakEntity};
use kiln_l10n::{tr, verbatim};

use crate::Workbench;
#[cfg(unix)]
use crate::ports_panel::{PortRow, PortSource};
use crate::workbench::toast::Toast;

/// Forwards a host port, the first, here, from a background thread, asking
/// for the local port that's second: where it listens locally. A window's
/// `Forwards::forward`.
pub(crate) type Forwarder = Arc<dyn Fn(u16, u16) -> io::Result<SocketAddr> + Send + Sync>;

/// Stops forwarding a host port. A window's `Forwards::stop`.
pub(crate) type Stopper = Arc<dyn Fn(u16) + Send + Sync>;

/// A forward to make: the host's port, the local one to ask for, and which
/// of the port's wants asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Start {
    pub(crate) port: u16,
    pub(crate) local: u16,
    want: u64,
}

/// What's left to do once a forward has been made, or failed to be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Done {
    Nothing,
    /// It was asked for in the browser.
    Open,
    /// It failed, and the port is no longer wanted: say why.
    Failed,
    /// No longer wanted: stop it.
    Stop,
    /// It was made, or failed, for a want that has since been replaced:
    /// stop it if it was made, then make this one.
    Replace {
        stop: bool,
        start: Start,
    },
}

/// The host ports wanted forwarded. A port has one operation in flight at a
/// time, and what comes of it is measured against what's wanted by then: a
/// late one neither clears nor stands in for a newer want.
#[derive(Default)]
pub(crate) struct Ledger {
    wanted: HashMap<u16, Wanted>,
    /// The ports with a forward being made.
    busy: HashSet<u16>,
    /// The number the next want gets.
    next: u64,
}

struct Wanted {
    want: u64,
    local: u16,
    /// Only runs declaring it want it: it goes with the last of them.
    held: bool,
    /// To be opened in the browser once forwarded.
    open: bool,
}

impl Ledger {
    pub(crate) fn is_wanted(&self, port: u16) -> bool {
        self.wanted.contains_key(&port)
    }

    /// Wants `port` forwarded at `local`, and opened if `open`; `held` if
    /// a run's declaration is why. A port wanted already keeps its local
    /// port. What to start now, if anything: nothing while one is in
    /// flight, nor for a port wanted already, unless to open it.
    pub(crate) fn want(&mut self, port: u16, local: u16, held: bool, open: bool) -> Option<Start> {
        let new = !self.wanted.contains_key(&port);
        if new {
            self.next += 1;
        }
        let next = self.next;
        let wanted = self.wanted.entry(port).or_insert(Wanted {
            want: next,
            local,
            held,
            open: false,
        });
        wanted.open |= open;
        if !(new || open) || !self.busy.insert(port) {
            return None;
        }
        Some(Start {
            port,
            local: wanted.local,
            want: wanted.want,
        })
    }

    /// `port` is forwarded already, and stays.
    #[cfg(unix)]
    pub(crate) fn forwarded(&mut self, port: u16) {
        self.next += 1;
        self.wanted.insert(
            port,
            Wanted {
                want: self.next,
                local: port,
                held: false,
                open: false,
            },
        );
    }

    /// `port` was asked for by the user: it outlasts any run.
    pub(crate) fn keep(&mut self, port: u16) {
        if let Some(wanted) = self.wanted.get_mut(&port) {
            wanted.held = false;
        }
    }

    /// `port` is no longer wanted, whoever asked (Stop Forwarding). Whether
    /// a forward of it is in flight: that one is stopped as it lands.
    #[cfg(unix)]
    pub(crate) fn unwant(&mut self, port: u16) -> bool {
        self.wanted.remove(&port);
        self.busy.contains(&port)
    }

    /// No run declares `port` any more. Whether to stop its forward now:
    /// one in flight is stopped as it lands.
    pub(crate) fn give_up(&mut self, port: u16) -> bool {
        if !self.wanted.get(&port).is_some_and(|wanted| wanted.held) {
            return false;
        }
        self.wanted.remove(&port);
        !self.busy.contains(&port)
    }

    /// The forward `started` asked for was made, or failed to be.
    pub(crate) fn done(&mut self, started: Start, made: bool) -> Done {
        let port = started.port;
        self.busy.remove(&port);
        let Some(wanted) = self.wanted.get_mut(&port) else {
            return if made { Done::Stop } else { Done::Nothing };
        };
        if wanted.want != started.want && !(made && wanted.local == started.local) {
            self.busy.insert(port);
            let start = Start {
                port,
                local: wanted.local,
                want: wanted.want,
            };
            return Done::Replace { stop: made, start };
        }
        if !made {
            self.wanted.remove(&port);
            return Done::Failed;
        }
        match std::mem::take(&mut wanted.open) {
            true => Done::Open,
            false => Done::Nothing,
        }
    }
}

/// A remote window's detected ports.
pub(crate) struct RemotePorts {
    /// The host as typed, as the toast names it.
    host: String,
    /// The window the toasts show in.
    workbench: WeakEntity<Workbench>,
    forward: Forwarder,
    stop: Stopper,
    /// The ports the host's last report named.
    listening: HashSet<u16>,
    /// That report, for the Ports tab's processes.
    heard: Vec<Listening>,
    /// The ports the user forwarded (Forward a Port…, a row's Forward):
    /// the Ports tab's "Added".
    added: HashSet<u16>,
    /// The ports offered, or left to `remote.auto_forward`: each is, on
    /// its first appearance only.
    offered: HashSet<u16>,
    /// The ports forwarded, or being forwarded.
    ledger: Ledger,
    /// The ports `remote.ports` names, with their local ports, whether or
    /// not they could be forwarded: no run's end stops them.
    configured: HashMap<u16, u16>,
    /// The ports the runs under way declare, each with every run declaring
    /// it, by its number, and the local port that run asks for.
    declared: HashMap<u16, Vec<(u64, u16)>>,
    /// The name of each run under way that declares ports, by its number.
    runs: HashMap<u64, String>,
    /// The number the next declaration gets.
    next_run: u64,
    /// Where a declaration says it's over.
    over: async_channel::Sender<u64>,
    _over: Task<()>,
    _reports: Task<()>,
}

impl RemotePorts {
    /// Offers the ports `reports` names in `workbench`'s window as each
    /// first appears, forwarding them through `forward`. Each report is
    /// the host's whole set.
    pub(crate) fn new(
        host: String,
        workbench: WeakEntity<Workbench>,
        reports: async_channel::Receiver<Vec<Listening>>,
        forward: Forwarder,
        stop: Stopper,
        cx: &mut Context<Self>,
    ) -> Self {
        let (over, ended) = async_channel::unbounded();
        let ended = cx.spawn(async move |ports, cx| {
            while let Ok(run) = ended.recv().await {
                if ports
                    .update(cx, |ports, cx| ports.release(run, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        let reports = cx.spawn(async move |ports, cx| {
            while let Ok(report) = reports.recv().await {
                if (ports.update(cx, |ports, cx| ports.report(&report, cx))).is_err() {
                    return;
                }
            }
        });
        Self {
            host,
            workbench,
            forward,
            stop,
            listening: HashSet::new(),
            heard: Vec::new(),
            added: HashSet::new(),
            offered: HashSet::new(),
            ledger: Ledger::default(),
            configured: HashMap::new(),
            declared: HashMap::new(),
            runs: HashMap::new(),
            next_run: 0,
            over,
            _over: ended,
            _reports: reports,
        }
    }

    /// `ports`, which a run or task configuration declares, each the host's
    /// port and the local one it asks for, are forwarded without asking:
    /// now, those listening already, and the others when they appear. The
    /// run holds what this returns, and drops it as it ends. The Ports tab
    /// names the run, `name`, as their source.
    pub(crate) fn declare(
        &mut self,
        name: &str,
        ports: impl IntoIterator<Item = (u16, u16)>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        self.next_run += 1;
        let run = self.next_run;
        self.runs.insert(run, name.to_owned());
        for (port, local) in ports {
            self.declared.entry(port).or_default().push((run, local));
            if self.listening.contains(&port) {
                self.forward_declared(port, cx);
            }
        }
        // A forward's source may be the run's now.
        cx.notify();
        let over = self.over.clone();
        Subscription::new(move || {
            over.try_send(run).ok();
        })
    }

    /// Run `run` is over: the ports no other declares are given up, and the
    /// forwards made for them stop.
    fn release(&mut self, run: u64, cx: &mut Context<Self>) {
        let mut given_up = Vec::new();
        self.runs.remove(&run);
        self.declared.retain(|&port, runs| {
            runs.retain(|&(declaring, _)| declaring != run);
            if runs.is_empty() {
                given_up.push(port);
            }
            !runs.is_empty()
        });
        for port in given_up {
            if auto_forward(cx) != AutoForward::Forward && self.ledger.give_up(port) {
                (self.stop)(port);
            }
        }
        // A forward stopped, or its source is no longer the run's.
        cx.notify();
    }

    /// The name of the latest run under way that declares `port`.
    #[cfg(unix)]
    fn declarer(&self, port: u16) -> Option<String> {
        let &(run, _) = self.declared.get(&port)?.last()?;
        self.runs.get(&run).cloned()
    }

    /// Forwards a port a run declares, at the local port `remote.ports`
    /// gives it, else the one the latest run asks for.
    fn forward_declared(&mut self, port: u16, cx: &mut Context<Self>) {
        let asked = (self.declared.get(&port))
            .and_then(|runs| runs.last())
            .map_or(port, |&(_, local)| local);
        let held = !self.configured.contains_key(&port);
        self.forward(port, asked, held, false, cx);
    }

    /// `remote.ports` names these host ports, each with its local one.
    #[cfg(any(unix, test))]
    pub(crate) fn configure(&mut self, ports: impl IntoIterator<Item = (u16, u16)>) {
        self.configured.extend(ports);
    }

    /// `ports` are forwarded here already, as `remote.ports` has them: they
    /// aren't offered.
    #[cfg(unix)]
    pub(crate) fn already_forwarded(&mut self, ports: impl IntoIterator<Item = u16>) {
        for port in ports {
            self.ledger.forwarded(port);
        }
    }

    /// Toasts show in `workbench`'s window from now on.
    #[cfg(unix)]
    pub(crate) fn show_in(&mut self, workbench: WeakEntity<Workbench>) {
        self.workbench = workbench;
    }

    /// Forwards host `port` at `local`, as the user asked (Forward a Port…,
    /// a row's Forward), then opens it in the browser if `open`. It outlasts
    /// any run that declares it.
    #[cfg(unix)]
    pub(crate) fn add(&mut self, port: u16, local: u16, open: bool, cx: &mut Context<Self>) {
        self.added.insert(port);
        self.offered.insert(port);
        self.forward(port, local, false, open, cx);
        self.ledger.keep(port);
        cx.notify();
    }

    /// Stops forwarding host `port` (a row's Stop Forwarding), whoever
    /// forwarded it. It isn't offered again while it listens.
    #[cfg(unix)]
    pub(crate) fn stop_forwarding(&mut self, port: u16, cx: &mut Context<Self>) {
        self.added.remove(&port);
        self.offered.insert(port);
        if !self.ledger.unwant(port) {
            (self.stop)(port);
        }
        cx.notify();
    }

    /// The Ports tab's rows: `forwarded`, the window's forwards as they
    /// listen (each its source Settings or Added), each with the process
    /// the host heard on its port and where it came from, then the ports
    /// heard of that aren't forwarded, dimmed; by port.
    #[cfg(unix)]
    pub(crate) fn rows(&self, forwarded: Vec<PortRow>) -> Vec<PortRow> {
        let process = |port: u16| {
            let heard = self.heard.iter().find(|heard| heard.port == port);
            let pid = heard.map(|heard| heard.pid).filter(|&pid| pid != 0);
            (heard.and_then(|heard| heard.process.clone()), pid)
        };
        let mut rows: Vec<PortRow> = (forwarded.into_iter())
            .map(|mut row| {
                row.source = match row.source {
                    PortSource::Settings => PortSource::Settings,
                    _ if self.added.contains(&row.port) => PortSource::Added,
                    _ if let Some(name) = self.declarer(row.port) => PortSource::Task(name),
                    _ => PortSource::Detected,
                };
                (row.process, row.pid) = process(row.port);
                row
            })
            .collect();
        for heard in &self.heard {
            if rows.iter().any(|row| row.port == heard.port) {
                continue;
            }
            let (process, pid) = process(heard.port);
            rows.push(PortRow {
                port: heard.port,
                local: None,
                requested: heard.port,
                process,
                pid,
                source: PortSource::Detected,
            });
        }
        rows.sort_by_key(|row| row.port);
        rows
    }

    fn report(&mut self, report: &[Listening], cx: &mut Context<Self>) {
        if self.heard != report {
            self.heard = report.to_vec();
            cx.notify();
        }
        let before = std::mem::take(&mut self.listening);
        self.listening = report.iter().map(|listening| listening.port).collect();
        let appeared: Vec<u16> = (report.iter())
            .map(|listening| listening.port)
            .filter(|port| !before.contains(port))
            .collect();
        for port in appeared {
            self.appeared(port, cx);
        }
    }

    fn appeared(&mut self, port: u16, cx: &mut Context<Self>) {
        if self.declared.contains_key(&port) {
            return self.forward_declared(port, cx);
        }
        if self.ledger.is_wanted(port) || !self.offered.insert(port) {
            return;
        }
        match auto_forward(cx) {
            AutoForward::Off => {}
            AutoForward::Forward => self.forward(port, port, false, false, cx),
            AutoForward::Notify => self.offer(port, cx),
        }
    }

    /// "Port 5173 is listening on neon": Open in Browser, or Forward.
    fn offer(&self, port: u16, cx: &mut Context<Self>) {
        let message = tr!(
            "workbench-remote-port-listening",
            port = port.to_string(),
            host = self.host.clone()
        );
        let titles = vec![
            tr!("workbench-remote-port-open-in-browser").to_string(),
            tr!("workbench-remote-port-forward").to_string(),
        ];
        let (answer, answered) = async_channel::bounded(1);
        let toast = Toast::info(message.to_string()).choices(titles, move |choice| {
            answer.try_send(choice).ok();
        });
        self.toast(toast, cx);
        cx.spawn(async move |ports, cx| {
            // Open in Browser is the first; none if the toast went unanswered.
            if let Ok(Some(choice)) = answered.recv().await {
                (ports.update(cx, |ports, cx| {
                    // Asked for: it outlasts any run that declares it.
                    ports.ledger.keep(port);
                    ports.forward(port, port, false, choice == 0, cx);
                }))
                .ok();
            }
        })
        .detach();
    }

    /// Forwards `port` at `local`, or at its `remote.ports` one, then
    /// opens it in the browser if `open`; a failure says why, and lets a
    /// later appearance or declaration try again. A port forwarded already
    /// isn't again, unless it's to be opened.
    fn forward(&mut self, port: u16, local: u16, held: bool, open: bool, cx: &mut Context<Self>) {
        let local = self.configured.get(&port).copied().unwrap_or(local);
        if let Some(start) = self.ledger.want(port, local, held, open) {
            self.start(start, cx);
        }
    }

    /// Makes the forward `start` asks for, off this thread.
    fn start(&mut self, start: Start, cx: &mut Context<Self>) {
        let forward = self.forward.clone();
        let forwarding = cx.background_spawn(async move { forward(start.port, start.local) });
        cx.spawn(async move |ports, cx| {
            let forwarded = forwarding.await;
            (ports.update(cx, |ports, cx| ports.done(start, forwarded, cx))).ok();
        })
        .detach();
    }

    fn done(&mut self, start: Start, forwarded: io::Result<SocketAddr>, cx: &mut Context<Self>) {
        let port = start.port;
        cx.notify();
        match (self.ledger.done(start, forwarded.is_ok()), forwarded) {
            (Done::Open, Ok(local)) => {
                cx.open_url(&format!(verbatim!("http://localhost:{}"), local.port()));
            }
            (Done::Stop, _) => (self.stop)(port),
            (Done::Replace { stop, start }, _) => {
                if stop {
                    (self.stop)(port);
                }
                self.start(start, cx);
            }
            (Done::Failed, Err(error)) => {
                self.added.remove(&port);
                log::warn!("can't forward port {port}: {error}");
                let title = tr!(
                    "workbench-remote-port-cant-forward",
                    port = port.to_string()
                );
                self.toast(
                    Toast::error(title.to_string()).detail(error.to_string()),
                    cx,
                );
            }
            _ => {}
        }
    }

    fn toast(&self, toast: Toast, cx: &mut App) {
        let Some(workbench) = self.workbench.upgrade() else {
            return;
        };
        let layer = workbench.read(cx).toasts.clone();
        layer.update(cx, |layer, cx| layer.push(toast, cx));
    }
}

/// `remote.auto_forward`, from user settings.
fn auto_forward(cx: &App) -> AutoForward {
    (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
        .map_or_else(AutoForward::default, |settings| {
            settings.settings().remote.auto_forward
        })
}

/// The reports of the subscription `subscribe` makes, as a channel the UI
/// thread can await, fed from a thread of its own, which `subscribe` runs
/// on: it may wait for the host. Dropping the channel's receiver lets go of
/// the subscription at once, cancelling it, whether or not a report comes;
/// the subscription ending, or not starting, closes the channel.
pub(crate) fn reports(
    subscribe: impl FnOnce() -> io::Result<fe_host::Subscription<Vec<Listening>>> + Send + 'static,
) -> io::Result<async_channel::Receiver<Vec<Listening>>> {
    let (sender, reports) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("remote-ports".into())
        .spawn(move || {
            let (items, source) = match subscribe() {
                Ok(subscription) => subscription.into_parts(),
                Err(error) => return log::warn!("can't watch the host's ports: {error}"),
            };
            let watching = sender.clone();
            let watched = std::thread::Builder::new()
                .name("remote-ports-watch".into())
                .spawn(move || {
                    // Closed: the receiver went, or the reports ended.
                    futures::executor::block_on(watching.closed());
                    drop(source);
                });
            if let Err(error) = watched {
                return log::warn!("can't watch the host's ports: {error}");
            }
            while let Ok(report) = items.recv() {
                if sender.send_blocking(report).is_err() {
                    return;
                }
            }
            sender.close();
        })?;
    Ok(reports)
}
