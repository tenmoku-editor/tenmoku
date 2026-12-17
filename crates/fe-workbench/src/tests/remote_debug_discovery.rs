//! A remote window's debug adapter is found on the host (T550; D § 11, the
//! debug row), not through this machine's registry: Start Debugging hands
//! the host's launcher the adapter's command as written, and the host's
//! `which` and login `PATH` find it. An adapter only the host has is
//! accepted, and a local window's lookup is unchanged.
//!
//! The session is `tenmoku-server`'s, in process, with a process host of
//! the test's: it has the adapter in a bin that isn't on this machine and
//! starts nothing, so a launch that reaches it says what it was asked to
//! run. A local path (the in-process server's own `Hosts::local()`) could
//! look right here and be wrong remotely, so the host's answer is its own.

#![cfg(unix)]

use std::{
    ffi::{OsStr, OsString},
    io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};

use fe_config::recent::ProjectLocation;
use fe_host::{ProcSpec, ProcessHost, ProcessIo};
use fe_remote_client::{Conn, Connection, RemoteAdapterLauncher, RemoteHost};
use fe_remote_proto::{Config as MuxConfig, Location, Mux, PathBytes};

use super::debug_commands::trusted;
use crate::{
    debug_session::{DebugHost, set_debug_host},
    workbench::toast::Level,
};

/// The host's bin, where its `which` finds each program. Not a folder here.
const HOST_BIN: &str = "/tenmoku-remote-test-host/bin";

/// The host's process host: it records each start and starts nothing.
#[derive(Clone, Default)]
struct HostProcs(Arc<Mutex<Vec<ProcSpec>>>);

impl ProcessHost for HostProcs {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        self.0.lock().unwrap().push(spec);
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a test host",
        ))
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        Some(Path::new(HOST_BIN).join(program))
    }

    fn login_path(&self) -> Option<OsString> {
        Some(HOST_BIN.into())
    }
}

/// The adapter launcher over a session on `procs`.
fn launcher_on(procs: HostProcs) -> RemoteAdapterLauncher {
    let hosts = tenmoku_server::Hosts {
        process: Arc::new(procs),
        ..tenmoku_server::Hosts::local()
    };
    let (client, server) = UnixStream::pair().unwrap();
    let config = tenmoku_server::Config {
        hosts: Arc::new(move || hosts.clone()),
        ..Default::default()
    };
    let server = tenmoku_server::socket_link(server).unwrap();
    thread::spawn(move || tenmoku_server::serve(server, config));
    let link = tenmoku_server::socket_link(client).unwrap();
    let mux = MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "neon".into(),
        path: PathBytes(b"/tenmoku-remote-test/app".to_vec()),
    };
    let (mux, welcome) = Mux::client(link, mux, location, None).unwrap();
    let conn = Conn::new(Connection::over(mux, welcome));
    RemoteAdapterLauncher::new(RemoteHost::new(conn))
}

/// A window whose launch file's adapter is the stdio adapter `host-only-dap`, which this
/// machine hasn't, on `neon` if `remote`, its adapters launching on
/// `procs`'s session.
fn window(
    cx: &mut gpui::TestAppContext,
    remote: bool,
    procs: HostProcs,
) -> super::debug_commands::Debug<'_> {
    let debug = trusted(cx, |_| fe_dap::fake::Script::default());
    let host = DebugHost {
        launcher: Some(Arc::new(launcher_on(procs))),
        clock: Arc::new(fe_dap::SystemClock),
        specs: vec![fe_dap::AdapterSpec {
            types: vec!["fake".into()],
            languages: vec!["rust".into()],
            ..fe_dap::AdapterSpec::new("fake", "host-only-dap")
        }],
        ptrace_scope: Arc::new(|| None),
        login: Some(Arc::new(fe_lsp::LoginPath::new(PathBuf::new()))),
        os: fe_dap::HostOs::Linux,
    };
    let workbench = debug.workbench.clone();
    let location =
        remote.then(|| ProjectLocation::parse("ssh://neon/tenmoku-remote-test/app").unwrap());
    debug.cx.update(|_, cx| {
        set_debug_host(cx, host);
        workbench.update(cx, |workbench, _| workbench.location = location);
    });
    debug
}

#[gpui::test]
fn a_remote_window_launches_an_adapter_only_the_host_has_on_the_host(
    cx: &mut gpui::TestAppContext,
) {
    let procs = HostProcs::default();
    let mut debug = window(cx, true, procs.clone());
    debug.start("main");
    debug.until("the host asked to start the adapter", |_| {
        !procs.0.lock().unwrap().is_empty()
    });
    let started = procs.0.lock().unwrap()[0].clone();
    // Where the host's `which` has it, which no folder of this machine's is.
    assert_eq!(
        started.program,
        Path::new(HOST_BIN).join("host-only-dap").into_os_string()
    );
    assert!(!Path::new(HOST_BIN).exists());
    // No "adapter not found" from this machine's registry.
    let toasts = debug.toasts();
    assert!(
        toasts
            .iter()
            .all(|(_, text)| !text.contains("host-only-dap") || !text.contains("not found")),
        "{toasts:?}"
    );
}

#[gpui::test]
fn a_local_window_still_looks_the_adapter_up_here(cx: &mut gpui::TestAppContext) {
    let procs = HostProcs::default();
    let mut debug = window(cx, false, procs.clone());
    debug.start("main");
    debug.until("the adapter's refusal", |debug| {
        debug
            .toasts()
            .iter()
            .any(|(level, _)| *level == Level::Error)
    });
    // This machine's registry found no host-only-dap, so nothing was launched.
    assert!(procs.0.lock().unwrap().is_empty());
}
