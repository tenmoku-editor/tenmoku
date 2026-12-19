//! The Open Remote sheet under its connect's sign-in prompt (design § 2.2;
//! design-system.md "The Open Remote sheet"): drawn under it, waiting, and
//! active again once it goes. Any other modal closes it.

#![cfg(unix)]

use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc},
};

use fe_git::{AskpassRequest, askpass::Withdrawn};
use fe_remote_client::{ConnectError, Failed};
use fe_test_support::{draw, press, type_text};
use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln_shell::{ModalId, command_palette::COMMAND_PALETTE};

use super::remote_connect::{cancel_waiting, wait, when};
use crate::{
    Dial, Launch, Workbench,
    git_askpass::GIT_ASKPASS,
    remote_connect::{ConnectSheet, REMOTE_CONNECT, open_connect_sheet, set_host_files},
    remote_window::dial_on_threads,
};

/// A local window with no folder, its sheet connecting to `neon` once
/// `dialer` is set, the files it reads and writes under `dir`.
fn window<'a>(
    dir: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = super::open(cx, launch);
    let dir = dir.to_owned();
    cx.update(|window, cx| {
        window.activate_window();
        crate::workbench::recent_picker::set_recent_file(cx, dir.join("recent.toml"));
        set_host_files(cx, dir.join("ssh_config"), dir.join("typed-hosts.txt"));
    });
    (workbench, cx)
}

/// Opens the sheet and connects to `neon`.
fn connect(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<ConnectSheet> {
    let sheet = cx.update(|window, cx| open_connect_sheet(workbench, window, cx));
    draw(cx);
    type_text("neon", cx);
    press("enter", cx);
    sheet
}

fn modal(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<ModalId> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.shell().read(cx).modals().read(cx).modal()
    })
}

#[gpui::test]
fn the_sheet_is_drawn_under_the_sign_in_prompt(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = window(dir.path(), cx);
    // The dial waits to be told, asks for a password in the window as
    // ssh's askpass does, tells the answer, and then waits for its cancel.
    let (go, going) = mpsc::channel::<()>();
    let going = Mutex::new(going);
    let (answered, answer) = async_channel::unbounded();
    cx.update(|_, cx| {
        let helper = vec!["tenmoku".into(), "--askpass".into()];
        crate::git_askpass::set_git_askpass(cx, helper, dir.path().join("askpass"));
        dial_on_threads(cx);
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                going.lock().unwrap().recv().unwrap();
                let sign_in = dial.sign_in.as_ref().expect("the window's sign-in");
                let request = AskpassRequest {
                    remote: "neon".into(),
                    prompt: "Password:".into(),
                };
                let typed = (sign_in.answer)(&request, &Withdrawn::default());
                answered.send_blocking(typed).unwrap();
                futures::executor::block_on(dial.cancel.cancelled());
                Err(Failed {
                    error: ConnectError::Cancelled {
                        host: "neon".into(),
                    },
                    log: String::new(),
                })
            }),
        )
    });
    let sheet = connect(&workbench, cx);
    draw(cx);
    // The Connecting step's body has focus, not the sheet's own handle.
    let body = cx.update(|window, cx| window.focused(cx)).expect("focus");
    go.send(()).unwrap();

    let layer = workbench.read_with(cx, |workbench, cx| {
        workbench.shell().read(cx).modals().clone()
    });
    when(&layer, |layer, _| layer.modal() == Some(GIT_ASKPASS), cx);
    assert!(
        cx.debug_bounds("remote-connect-sheet").is_some(),
        "the sheet stays drawn"
    );
    assert!(!sheet.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(
        sheet
            .read_with(cx, |sheet, cx| sheet.status_line(cx))
            .as_deref(),
        Some("Waiting for you to sign in to neon")
    );
    assert!(!cx.update(|window, _| body.is_focused(window)));

    type_text("hunter2", cx);
    press("enter", cx);
    assert_eq!(wait(&answer, cx).as_deref(), Some("hunter2"));
    assert_eq!(modal(&workbench, cx), Some(REMOTE_CONNECT));
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_connecting()));
    assert!(cx.update(|window, _| body.is_focused(window)));

    press("escape", cx);
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_closed()));
    assert_eq!(modal(&workbench, cx), None);
}

#[gpui::test]
fn the_command_palette_still_closes_the_sheet(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = window(dir.path(), cx);
    let (waiting, cancelled) = cancel_waiting(false, cx);
    let sheet = connect(&workbench, cx);
    wait(&waiting, cx);

    press("cmd-shift-p", cx);
    assert_eq!(modal(&workbench, cx), Some(COMMAND_PALETTE));
    assert!(wait(&cancelled, cx), "the dial was cancelled");
    assert!(sheet.read_with(cx, |sheet, _| sheet.is_closed()));
    assert!(cx.debug_bounds("remote-connect-sheet").is_none());
}
