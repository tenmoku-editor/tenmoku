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
//! whatever the setting says, and whether or not it was seen before. A port
//! is offered once: one that closes and listens again isn't offered again,
//! nor is one the window forwarded. A port is forwarded once, unless the
//! forward fails, which says why in an error toast.

use std::collections::HashSet;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use fe_config::remote_settings::AutoForward;
use fe_remote_proto::Listening;
use gpui::{App, AppContext as _, Context, Task, WeakEntity};
use kiln_l10n::{tr, verbatim};

use crate::Workbench;
use crate::workbench::toast::Toast;

/// Forwards a host port here, from a background thread: where it listens
/// locally. A window's `Forwards::forward`.
pub(crate) type Forwarder = Arc<dyn Fn(u16) -> io::Result<SocketAddr> + Send + Sync>;

/// A remote window's detected ports.
pub(crate) struct RemotePorts {
    /// The host as typed, as the toast names it.
    host: String,
    /// The window the toasts show in.
    workbench: WeakEntity<Workbench>,
    forward: Forwarder,
    /// The ports the host's last report named.
    listening: HashSet<u16>,
    /// The ports offered, or left to `remote.auto_forward`: each is, on
    /// its first appearance only.
    offered: HashSet<u16>,
    /// The ports forwarded, or being forwarded.
    forwarded: HashSet<u16>,
    /// The ports a run or task configuration declares.
    declared: HashSet<u16>,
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
        cx: &mut Context<Self>,
    ) -> Self {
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
            listening: HashSet::new(),
            offered: HashSet::new(),
            forwarded: HashSet::new(),
            declared: HashSet::new(),
            _reports: reports,
        }
    }

    /// `ports`, which a run or task configuration declares, are forwarded
    /// without asking: now, those listening already, and the others when
    /// they appear. No configuration declares one until T2491.
    #[cfg(test)]
    pub(crate) fn declare(&mut self, ports: impl IntoIterator<Item = u16>, cx: &mut Context<Self>) {
        for port in ports {
            self.declared.insert(port);
            if self.listening.contains(&port) {
                self.forward(port, false, cx);
            }
        }
    }

    /// `ports` are forwarded here already, as `remote.ports` has them: they
    /// aren't offered.
    #[cfg(unix)]
    pub(crate) fn already_forwarded(&mut self, ports: impl IntoIterator<Item = u16>) {
        self.forwarded.extend(ports);
    }

    /// Toasts show in `workbench`'s window from now on.
    #[cfg(unix)]
    pub(crate) fn show_in(&mut self, workbench: WeakEntity<Workbench>) {
        self.workbench = workbench;
    }

    fn report(&mut self, report: &[Listening], cx: &mut Context<Self>) {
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
        if self.declared.contains(&port) {
            return self.forward(port, false, cx);
        }
        if self.forwarded.contains(&port) || !self.offered.insert(port) {
            return;
        }
        match auto_forward(cx) {
            AutoForward::Off => {}
            AutoForward::Forward => self.forward(port, false, cx),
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
                (ports.update(cx, |ports, cx| ports.forward(port, choice == 0, cx))).ok();
            }
        })
        .detach();
    }

    /// Forwards `port` off this thread, then opens it in the browser if
    /// `open`; a failure says why, and lets a later appearance or
    /// declaration try again. A port forwarded already isn't again, unless
    /// it's to be opened.
    fn forward(&mut self, port: u16, open: bool, cx: &mut Context<Self>) {
        if !self.forwarded.insert(port) && !open {
            return;
        }
        let forward = self.forward.clone();
        let forwarding = cx.background_spawn(async move { forward(port) });
        cx.spawn(async move |ports, cx| {
            let forwarded = forwarding.await;
            (ports.update(cx, |ports, cx| match forwarded {
                Ok(local) if open => {
                    cx.open_url(&format!(verbatim!("http://localhost:{}"), local.port()))
                }
                Ok(_) => {}
                Err(error) => {
                    log::warn!("can't forward port {port}: {error}");
                    ports.forwarded.remove(&port);
                    let title = tr!(
                        "workbench-remote-port-cant-forward",
                        port = port.to_string()
                    );
                    ports.toast(
                        Toast::error(title.to_string()).detail(error.to_string()),
                        cx,
                    );
                }
            }))
            .ok();
        })
        .detach();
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
