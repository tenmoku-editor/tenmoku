//! A remote debug session whose adapter's stream has a gap ends with "Debug
//! session ended: the connection to neon was lost" (D § 7, *Debug
//! adapter*: DAP has no resync); a stream that resumes with no gap goes on,
//! its requests in flight completing.
//!
//! The adapter is fe-dap's fake, behind a launcher that gives its output
//! what `RemoteAdapterLauncher`'s has (`dap_launcher::LinkLost`): a read
//! that fails with [`RemoteAdapterLauncher::LINK_LOST`] when a gap cut the
//! stream, and one that waits, then goes on, over a link that came back.

#![cfg(unix)]

use std::{
    future::Future,
    io,
    path::Path,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
};

use fe_config::recent::ProjectLocation;
use fe_dap::{
    AdapterIo, AdapterLauncher, AdapterProcess, AdapterSpec, AdapterTransport, ExitInfo, HostOs,
    LaunchCancel, SessionState, SystemClock, fake::FakeLauncher,
};
use fe_remote_client::RemoteAdapterLauncher;
use futures::AsyncRead;
use gpui::TestAppContext;

use super::debug_commands::{Debug, script, spinning, trusted};
use crate::{
    debug_session::{DebugHost, set_debug_host},
    workbench::toast::Level,
};

/// What the adapter's link is doing.
#[derive(Default)]
enum Link {
    #[default]
    Up,
    /// Down: reads wait, as through a reconnect.
    Down(Option<Waker>),
    /// A gap cut the stream: reads fail.
    Gap,
}

/// How the adapter goes once the stream is cut.
#[derive(Default)]
struct Going {
    /// The adapter exits, and the session sees it before the stream's error
    /// (the race `drain_after_exit` settles).
    exit_first: bool,
    /// The exit has been seen.
    seen: bool,
    /// The error is a relay's that dropped, not a gap.
    relay: bool,
    output: Option<Waker>,
    process: Option<Waker>,
}

#[derive(Clone, Default)]
struct Cut(Arc<Mutex<Link>>, Arc<AtomicUsize>, Arc<Mutex<Going>>);

impl Cut {
    fn set(&self, to: Link) {
        let was = std::mem::replace(&mut *self.0.lock().unwrap(), to);
        if let Link::Down(Some(waker)) = was {
            waker.wake();
        }
        if let Some(waker) = self.2.lock().unwrap().process.take() {
            waker.wake();
        }
    }
}

/// The adapter's process, which exits when the stream is cut if it is to.
struct Leaving(Box<dyn AdapterProcess>, Cut);

impl AdapterProcess for Leaving {
    fn id(&self) -> Option<u32> {
        self.0.id()
    }

    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        let cut = self.1.clone();
        if !cut.2.lock().unwrap().exit_first {
            return self.0.exited();
        }
        Box::pin(std::future::poll_fn(move |cx| {
            if !matches!(*cut.0.lock().unwrap(), Link::Gap) {
                cut.2.lock().unwrap().process = Some(cx.waker().clone());
                return Poll::Pending;
            }
            let mut going = cut.2.lock().unwrap();
            going.seen = true;
            if let Some(waker) = going.output.take() {
                waker.wake();
            }
            Poll::Ready(ExitInfo::default())
        }))
    }

    fn kill(&mut self) {
        self.0.kill();
    }
}

struct Output {
    inner: Pin<Box<dyn AsyncRead + Send>>,
    cut: Cut,
}

impl AsyncRead for Output {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self.cut.0.lock().unwrap() {
            Link::Up => {}
            Link::Down(waker) => {
                *waker = Some(cx.waker().clone());
                self.cut.1.fetch_add(1, Ordering::SeqCst);
                return Poll::Pending;
            }
            Link::Gap => {
                let mut going = self.cut.2.lock().unwrap();
                // Not before the exit has been seen, if it goes first.
                if going.exit_first && !going.seen {
                    going.output = Some(cx.waker().clone());
                    return Poll::Pending;
                }
                let lost = RemoteAdapterLauncher::LINK_LOST;
                return Poll::Ready(Err(if going.relay {
                    // As the relay's own error says it, after the text.
                    let why = format!("{lost}: the relay was dropped");
                    io::Error::new(io::ErrorKind::ConnectionAborted, why)
                } else {
                    io::Error::new(io::ErrorKind::ConnectionReset, lost)
                }));
            }
        }
        self.inner.as_mut().poll_read(cx, buf)
    }
}

struct Cutting {
    fake: Arc<FakeLauncher>,
    cut: Cut,
}

impl AdapterLauncher for Cutting {
    fn launch(
        &self,
        spec: &AdapterSpec,
        cwd: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<AdapterIo> {
        let io = self.fake.launch(spec, cwd, cancel)?;
        Ok(AdapterIo {
            output: Box::pin(Output {
                inner: io.output,
                cut: self.cut.clone(),
            }),
            process: Box::new(Leaving(io.process, self.cut.clone())),
            ..io
        })
    }
}

/// A remote window on `neon` whose adapter runs behind the cut.
fn on_neon(cx: &mut TestAppContext) -> (Debug<'_>, Cut, Arc<FakeLauncher>) {
    let debug = trusted(cx, |_| fe_dap::fake::Script::default());
    let fake = Arc::new(FakeLauncher::new(spinning(script(&debug.root))));
    let cut = Cut::default();
    let host = DebugHost {
        launcher: Some(Arc::new(Cutting {
            fake: fake.clone(),
            cut: cut.clone(),
        })),
        clock: Arc::new(SystemClock),
        specs: vec![AdapterSpec {
            types: vec!["fake".into()],
            languages: vec!["rust".into()],
            transport: AdapterTransport::Port(1),
            ..AdapterSpec::new("fake", "fake")
        }],
        ptrace_scope: Arc::new(|| None),
        login: None,
        os: HostOs::Linux,
    };
    let location = ProjectLocation::parse("ssh://neon/tenmoku-remote-test/app").unwrap();
    let workbench = debug.workbench.clone();
    debug.cx.update(|_, cx| {
        set_debug_host(cx, host);
        workbench.update(cx, |workbench, _| workbench.location = Some(location));
    });
    (debug, cut, fake)
}

#[gpui::test]
fn a_gap_in_the_adapters_stream_ends_the_session_as_a_lost_connection(cx: &mut TestAppContext) {
    let (mut debug, cut, _fake) = on_neon(cx);
    debug.start("main");
    debug.wait_state("running", |state| *state == SessionState::Running);
    cut.set(Link::Gap);
    // The adapter says something, which the session reads.
    debug.run("debug.pause");
    debug.wait_state("ended", SessionState::is_ended);
    let said = "Debug session ended: the connection to neon was lost";
    assert!(
        debug.toasts().contains(&(Level::Error, said.to_string())),
        "{:?}",
        debug.toasts()
    );
}

#[gpui::test]
fn a_gapless_resume_keeps_the_session_and_its_requests_in_flight(cx: &mut TestAppContext) {
    let (mut debug, cut, fake) = on_neon(cx);
    debug.start("main");
    debug.wait_state("running", |state| *state == SessionState::Running);
    cut.set(Link::Down(None));
    // A request sent while the link is down: the adapter has it, and its
    // answer is read only once the link is back.
    debug.run("debug.pause");
    let adapter = fake.wait_for_launch(0);
    debug.until("the adapter's pause", |_| {
        adapter.commands().iter().any(|sent| sent == "pause")
    });
    debug.until("the answer held by the link", |_| {
        cut.1.load(Ordering::SeqCst) > 0
    });
    assert_eq!(debug.state(), Some(SessionState::Running));
    cut.set(Link::Up);
    debug.wait_state("stopped", |state| *state == SessionState::Stopped);
    assert!(
        debug
            .toasts()
            .iter()
            .all(|(_, text)| !text.contains("was lost")),
        "{:?}",
        debug.toasts()
    );
}

/// Counts what the app's host (`DebugHost.launcher`) is asked to launch,
/// and starts nothing.
#[derive(Default)]
struct App(std::sync::atomic::AtomicUsize);

impl AdapterLauncher for App {
    fn launch(&self, _: &AdapterSpec, _: &Path, _: &LaunchCancel) -> io::Result<AdapterIo> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "the app's"))
    }
}

fn app_host(app: &Arc<App>) -> DebugHost {
    DebugHost {
        launcher: Some(app.clone()),
        ..DebugHost::default()
    }
}

/// Launches `spec` through `workbench`'s adapter launcher, on a thread of
/// its own: a launch blocks on the host.
fn launch(
    workbench: &gpui::Entity<crate::Workbench>,
    app: &Arc<App>,
    cwd: &Path,
    cx: &mut gpui::VisualTestContext,
) -> io::Result<AdapterIo> {
    let host = app_host(app);
    let launcher = workbench.read_with(cx, |workbench, cx| {
        workbench.adapter_launcher(
            &host,
            &fe_config::debug_settings::DebugSettings::default(),
            cx,
        )
    });
    let mut spec = AdapterSpec::new("sh", "/bin/sh");
    spec.args = vec!["-c".into(), "cat".into()];
    let cwd = cwd.to_owned();
    std::thread::spawn(move || launcher.launch(&spec, &cwd, &LaunchCancel::new()))
        .join()
        .unwrap()
}

#[gpui::test]
fn a_remote_windows_adapters_start_on_its_host_not_through_the_app(cx: &mut TestAppContext) {
    use super::remote_window::{HOST_ROOT, Served, app as open_app, neon, window_on};
    let served = Served::new(&[("README.md", "# app\n")]);
    open_app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let app = Arc::new(App::default());
    // The folder the host stands on, here: the host's process runs in it.
    let io = launch(&workbench, &app, served.real.path(), &mut vcx).expect("started on the host");
    assert_eq!(app.0.load(Ordering::SeqCst), 0, "the app's launcher");
    drop(io);
}

#[gpui::test]
fn a_local_windows_adapters_launch_through_the_apps_host(cx: &mut TestAppContext) {
    let debug = trusted(cx, |_| fe_dap::fake::Script::default());
    let app = Arc::new(App::default());
    let workbench = debug.workbench.clone();
    let error = launch(&workbench, &app, Path::new("/"), debug.cx)
        .err()
        .expect("the app's launcher refuses");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(app.0.load(Ordering::SeqCst), 1);
}

/// Cuts the link as `how` says, and says something the session reads.
fn ends_as_lost(cx: &mut TestAppContext, how: impl FnOnce(&mut Going)) {
    let (mut debug, cut, _fake) = on_neon(cx);
    how(&mut cut.2.lock().unwrap());
    debug.start("main");
    debug.wait_state("running", |state| *state == SessionState::Running);
    cut.set(Link::Gap);
    debug.run("debug.pause");
    debug.wait_state("ended", SessionState::is_ended);
    let said = "Debug session ended: the connection to neon was lost";
    assert!(
        debug.toasts().contains(&(Level::Error, said.to_string())),
        "{:?}",
        debug.toasts()
    );
}

#[gpui::test]
fn an_adapter_that_exits_before_its_gap_is_read_still_ends_as_a_lost_connection(
    cx: &mut TestAppContext,
) {
    ends_as_lost(cx, |going| going.exit_first = true);
}

#[gpui::test]
fn a_dropped_relay_ends_the_session_as_a_lost_connection(cx: &mut TestAppContext) {
    ends_as_lost(cx, |going| going.relay = true);
}

#[gpui::test]
fn a_relay_dropped_after_its_adapter_exited_ends_as_a_lost_connection(cx: &mut TestAppContext) {
    ends_as_lost(cx, |going| {
        going.relay = true;
        going.exit_first = true;
    });
}
