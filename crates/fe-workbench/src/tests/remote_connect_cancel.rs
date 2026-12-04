//! Cancelling a remote window's connect (T2055 review F3): the pill's
//! Cancel cancels the dial's token, and the connect's sign-in prompt in the
//! window closes as the cancelled connect withdraws it.

#![cfg(unix)]

use std::{
    ffi::OsStr,
    io,
    net::Shutdown,
    os::{fd::OwnedFd, unix::fs::PermissionsExt as _, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use fe_git::{Askpass, askpass::Session};
use fe_remote_client::{
    Cancel, ConnectError, Connector, Failed, Link, RemoteTransport, ServerSource,
};
use gpui::{TestAppContext, VisualTestContext};

use super::remote_window::{HOST_ROOT, Served, app, draw, neon, open_window, window_on};
use crate::{
    Dial, PillAction, PillState,
    git_askpass::{GIT_ASKPASS, prompts},
    remote_window::{link_of, run_action},
};

/// How long the test waits on the connect's threads, under a loaded gate.
const PATIENCE: Duration = Duration::from_secs(10);

/// Draws until `done`, as the connect's threads go on.
fn until(
    what: &str,
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        draw(cx);
        if done(cx) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("still waiting for {what} after {PATIENCE:?}");
}

#[gpui::test]
fn the_pills_cancel_cancels_the_dial_in_progress(cx: &mut TestAppContext) {
    app(cx);
    // Waits on its token, as a connect does on ssh: whether it was
    // cancelled, for each dial.
    let dials = Arc::new(Mutex::new(Vec::new()));
    let seen = dials.clone();
    cx.update(|cx| {
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                let deadline = Instant::now() + PATIENCE;
                while !dial.cancel.is_cancelled() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                seen.lock().unwrap().push(dial.cancel.is_cancelled());
                Err(Failed {
                    error: ConnectError::Cancelled {
                        host: "neon".into(),
                    },
                    log: "bootstrap: ssh neon\ncancelled\n".into(),
                })
            }),
        )
    });
    // The window's connect is under way: GPUI runs the dial on the test
    // thread, so it goes on once the test lets it, after the cancel.
    let window = cx.update(|cx| open_window(neon(Path::new(HOST_ROOT)), cx));
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    assert_eq!(
        link.read_with(cx, |link, _| link.pill_state()),
        PillState::Connecting
    );
    assert!(dials.lock().unwrap().is_empty(), "the dial hasn't ended");

    cx.update(|window, cx| {
        run_action(&link, PillAction::Cancel, workbench.downgrade(), window, cx)
    });
    draw(cx);
    assert_eq!(
        *dials.lock().unwrap(),
        [true],
        "the dial's token was cancelled"
    );
    assert_eq!(
        link.read_with(cx, |link, _| link.pill_state()),
        PillState::Disconnected
    );
    // Show Log has the cancelled connect's log.
    assert_eq!(
        link.read_with(cx, |link, _| link.log()),
        "bootstrap: ssh neon\ncancelled\n"
    );
}

/// An "ssh" that asks for a password through the askpass, then waits. Its
/// helper, the app's (`set_git_askpass`), is a script that writes down the
/// socket it's given, for the test to ask on as the helper would; the
/// child is `sleep`, its stdio a socket the link's cut shuts.
struct Asking;

impl RemoteTransport for Asking {
    fn spawn(&self, _: &[&OsStr], askpass: &Askpass) -> io::Result<Link> {
        let session = Session::start(askpass, "neon")?;
        Command::new(session.script()).arg("Password:").status()?;
        let (ours, theirs) = UnixStream::pair()?;
        let child = Command::new("sleep")
            .arg("600")
            .stdin(OwnedFd::from(theirs.try_clone()?))
            .stdout(OwnedFd::from(theirs))
            .spawn()?;
        let cut = ours.try_clone()?;
        Ok(Link {
            reader: Box::new(ours.try_clone()?),
            writer: Box::new(ours),
            child,
            keep: Some(Box::new(session)),
            cut: Some(Box::new(move || {
                let _ = cut.shutdown(Shutdown::Both);
            })),
        })
    }

    fn describe(&self) -> String {
        "ssh neon".into()
    }
}

#[gpui::test]
fn cancelling_a_connect_closes_its_sign_in_prompt_in_the_window(cx: &mut TestAppContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    let dir = tempfile::tempdir().unwrap();
    let asked = dir.path().join("asked");
    let helper = dir.path().join("helper");
    let script = format!(
        "#!/bin/sh\nprintf '%s' \"$1\" > '{}'\nexit 1\n",
        asked.display()
    );
    std::fs::write(&helper, script).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    cx.update(|cx| {
        let helper = vec![helper.into()];
        crate::git_askpass::set_git_askpass(cx, helper, dir.path().join("askpass"))
    });
    cx.update(|cx| served.dial(cx));
    let (workbench, mut vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let cx = &mut vcx;
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    let window = cx.update(|window, _| window.window_handle());

    // A connect whose prompts go to the window, as the link's do.
    let sign_in = link.update(cx, |link, cx| link.sign_in(window, Arc::new(|_| {}), cx));
    let connector = Connector {
        transport: Arc::new(Asking),
        host: "neon".into(),
        location: fe_remote_proto::Location {
            destination: "neon".into(),
            path: fe_remote_proto::PathBytes(HOST_ROOT.as_bytes().to_vec()),
        },
        source: ServerSource::NoRelease,
        mux: fe_remote_proto::Config::default(),
        sign_in: sign_in.expect("the window's sign-in"),
    };
    let cancel = Cancel::new();
    let (done, ended) = mpsc::channel();
    let connecting = cancel.clone();
    thread::spawn(move || {
        let _ = done.send(connector.connect_until(&connecting, |_| {}));
    });
    let mut socket = None;
    until("the askpass's socket", cx, |_| {
        socket = std::fs::read(&asked).ok().filter(|bytes| !bytes.is_empty());
        socket.is_some()
    });
    let socket = PathBuf::from(String::from_utf8(socket.unwrap()).unwrap());
    let (told, answer) = mpsc::channel();
    thread::spawn(move || {
        let _ = told.send(fe_git::askpass::ask(&socket, "Password:"));
    });
    let shows = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            workbench.shell().read(cx).modals().read(cx).modal() == Some(GIT_ASKPASS)
        })
    };
    until("the prompt", cx, |cx| shows(cx));

    cancel.cancel();
    until("the prompt to close", cx, |cx| {
        !shows(cx) && cx.update(|_, cx| prompts(cx).0.is_none())
    });
    let failed = ended.recv_timeout(PATIENCE).expect("the connect ends");
    let error = failed.err().expect("not connected").error;
    assert!(matches!(error, ConnectError::Cancelled { .. }), "{error:?}");
    assert_eq!(answer.recv_timeout(PATIENCE), Ok(None), "no answer");
}
