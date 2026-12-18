//! The Open Remote sheet's error step (design § 2.4; design-system.md "The
//! Open Remote sheet", Errors): a dialer failing with each cause shows that
//! cause's message and actions, and the actions do what they say.

#![cfg(unix)]

use std::{io, sync::Arc};

use fe_remote_client::{Asset, ConnectError, DownloadError, Failed, FetchError, VerifyError};
use fe_test_support::{draw, press, type_text};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::{
    Dial, Launch, Workbench,
    remote_connect::{ConnectSheet, open_connect_sheet},
};

fn window(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = super::open(cx, launch);
    cx.update(|window, _| window.activate_window());
    (workbench, cx)
}

/// Has every dial fail with the errors `errors` makes, in turn, the last
/// again once they run out.
fn failing(cx: &mut VisualTestContext, errors: Vec<Box<dyn Fn() -> ConnectError + Send + Sync>>) {
    let dials = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    cx.update(|_, cx| {
        crate::set_dialer(
            cx,
            Arc::new(move |_: Dial| {
                let at = dials.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err(Failed {
                    error: errors[at.min(errors.len() - 1)](),
                    log: "the log\n".into(),
                })
            }),
        )
    });
}

/// Opens the sheet and connects to `neon`, to the end of the connect.
fn connect(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<ConnectSheet> {
    let sheet = cx.update(|window, cx| open_connect_sheet(workbench, window, cx));
    draw(cx);
    type_text("neon", cx);
    press("enter", cx);
    cx.run_until_parked();
    draw(cx);
    sheet
}

type Shown = (bool, String, Vec<String>);

fn shown(sheet: &Entity<ConnectSheet>, cx: &mut VisualTestContext) -> Option<Shown> {
    sheet.read_with(cx, |sheet, _| sheet.error_shown())
}

fn error(host_key: bool, message: &str, actions: &[&str]) -> Option<Shown> {
    let actions = actions.iter().map(|action| (*action).to_owned()).collect();
    Some((host_key, message.to_owned(), actions))
}

fn download() -> FetchError {
    FetchError::Download {
        version: "0.3.0".into(),
        error: DownloadError::NoKey,
    }
}

fn archive(error: FetchError) -> ConnectError {
    ConnectError::Archive {
        asset: Asset::LinuxX86_64,
        error: io::Error::other(error),
    }
}

#[gpui::test]
fn each_cause_shows_its_message_and_actions(cx: &mut TestAppContext) {
    let (workbench, cx) = window(cx);
    let neon = || "neon".to_owned();
    let causes: Vec<(ConnectError, Option<Shown>)> = vec![
        (
            ConnectError::Ssh {
                host: neon(),
                line: "ssh: Could not resolve hostname neon".into(),
            },
            error(
                false,
                "Couldn't connect to neon: ssh: Could not resolve hostname neon",
                &["Retry", "Back", "Show Log"],
            ),
        ),
        (
            ConnectError::SignIn { host: neon() },
            error(
                false,
                "neon didn't accept the sign-in.",
                &["Retry", "Back", "Show Log"],
            ),
        ),
        (
            ConnectError::HostKeyChanged { host: neon() },
            error(
                true,
                "The host key for neon has changed. This could mean someone is intercepting \
                 the connection. Tenmoku won't connect until the key in ~/.ssh/known_hosts \
                 is fixed.",
                &["Back", "Show Log"],
            ),
        ),
        (
            ConnectError::Unsupported {
                os: "FreeBSD".into(),
                arch: "amd64".into(),
            },
            error(
                false,
                "tenmoku-server isn't built for FreeBSD amd64.",
                &["Back"],
            ),
        ),
        (
            ConnectError::NoRelease {
                asset: Asset::LinuxX86_64,
            },
            error(
                false,
                "This development build has no matching tenmoku-server release. Set \
                 remote.dev_server to a server built for linux-x86_64.",
                &["Open Settings", "Back"],
            ),
        ),
        (
            archive(download()),
            error(
                false,
                &format!(
                    "Couldn't download tenmoku-server 0.3.0: {}",
                    DownloadError::NoKey
                ),
                &["Retry", "Open Settings", "Back"],
            ),
        ),
        (
            archive(FetchError::Verify(VerifyError::Signature("bad".into()))),
            error(
                false,
                "The downloaded tenmoku-server failed its signature check and was deleted.",
                &["Retry", "Back", "Show Log"],
            ),
        ),
        (
            ConnectError::Install {
                host: neon(),
                message: "~/.cache isn't writable (mkdir: Permission denied)".into(),
            },
            error(
                false,
                "Couldn't install on neon: ~/.cache isn't writable (mkdir: Permission denied)",
                &["Back", "Show Log"],
            ),
        ),
        (
            ConnectError::DevServerBuild {
                theirs: "0.3.0+9f8e7d6".into(),
                ours: "0.3.0+ab12cd3-dirty".into(),
            },
            error(
                false,
                "remote.dev_server is build 0.3.0+9f8e7d6, this client is \
                 0.3.0+ab12cd3-dirty. Build it from the same checkout.",
                &["Open Settings", "Back", "Show Log"],
            ),
        ),
        (
            ConnectError::StillRefused {
                host: neon(),
                theirs: "0.2.9".into(),
            },
            error(
                false,
                "tenmoku-server on neon still refused the connection after reinstalling.",
                &["Back", "Show Log"],
            ),
        ),
    ];
    for (cause, expected) in causes {
        // The error is built again for each dial: it isn't `Clone`.
        let text = cause.to_string();
        let again: Box<dyn Fn() -> ConnectError + Send + Sync> = {
            let cause = std::sync::Mutex::new(Some(cause));
            Box::new(move || cause.lock().unwrap().take().expect("one dial"))
        };
        failing(cx, vec![again]);
        let sheet = connect(&workbench, cx);
        assert_eq!(shown(&sheet, cx), expected, "{text}");
        let icon = if expected.as_ref().is_some_and(|shown| shown.0) {
            "remote-connect-error-shield-alert"
        } else {
            "remote-connect-error-circle-x"
        };
        assert!(cx.debug_bounds(icon).is_some(), "{icon} for {text}");
        press("escape", cx);
    }
}

#[gpui::test]
fn retry_dials_again_and_back_returns_to_host(cx: &mut TestAppContext) {
    let (workbench, cx) = window(cx);
    failing(
        cx,
        vec![
            Box::new(|| ConnectError::SignIn {
                host: "neon".into(),
            }),
            Box::new(|| ConnectError::Ssh {
                host: "neon".into(),
                line: "timed out".into(),
            }),
        ],
    );
    let sheet = connect(&workbench, cx);
    assert_eq!(
        shown(&sheet, cx).unwrap().1,
        "neon didn't accept the sign-in."
    );
    // Enter runs the default, Retry: the second dial fails differently.
    press("enter", cx);
    cx.run_until_parked();
    draw(cx);
    assert_eq!(
        shown(&sheet, cx).unwrap().1,
        "Couldn't connect to neon: timed out"
    );
    // Back: the Host step, the field kept.
    sheet.update_in(cx, |sheet, window, cx| sheet.back(window, cx));
    draw(cx);
    assert_eq!(shown(&sheet, cx), None);
    assert_eq!(sheet.read_with(cx, |sheet, cx| sheet.host_text(cx)), "neon");
}
