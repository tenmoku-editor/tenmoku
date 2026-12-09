//! Show Log while a connect runs (T2055 review F8): the tab opens with the
//! lines so far and follows the ones after; once the connect has ended it
//! shows the log it kept.

#![cfg(unix)]

use std::{path::Path, sync::Arc};

use fe_remote_client::{ConnectError, Failed};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::remote_window::{HOST_ROOT, app, choose, draw, neon, open_window};
use crate::{
    Dial, PillAction, PillState, Workbench,
    remote_window::{link_of, run_action},
};

/// Logs a line to the dial's log, as the connector does as ssh talks,
/// then fails with that log. GPUI runs the dial on the test thread once
/// the test lets it, so it can't wait on the test: the lines before it
/// runs are written by the test to the same handle.
fn failing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::set_dialer(
            cx,
            Arc::new(|dial: Dial| {
                Err(Failed {
                    error: ConnectError::Cancelled {
                        host: "neon".into(),
                    },
                    log: dial.log.text(),
                })
            }),
        )
    });
}

/// The text of the pane's active tab.
fn shown(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (String, bool) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let editor = pane.read_with(cx, |pane, _| pane.active_editor().cloned().unwrap());
    editor.read_with(cx, |editor, _| {
        (editor.model().text().to_string(), editor.is_read_only())
    })
}

#[gpui::test]
fn show_log_while_connecting_opens_with_the_lines_so_far_and_follows(cx: &mut TestAppContext) {
    app(cx);
    failing(cx);
    // The connect is under way: its dial hasn't run.
    let window = cx.update(|cx| open_window(neon(Path::new(HOST_ROOT)), cx));
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    let live = link.read_with(cx, |link, _| link.live.clone());
    live.note("first");
    cx.update(|window, cx| {
        run_action(
            &link,
            PillAction::ShowLog,
            workbench.downgrade(),
            window,
            cx,
        )
    });
    let (text, read_only) = shown(&workbench, cx);
    assert_eq!(text, "bootstrap: first\n");
    assert!(read_only, "a log isn't edited");
    live.note("second");
    // The dial can't end before the link is told, or the window's read of
    // the host waits on it: cancel, then let the dial run.
    cx.update(|window, cx| {
        run_action(&link, PillAction::Cancel, workbench.downgrade(), window, cx)
    });
    draw(cx);
    let (text, _) = shown(&workbench, cx);
    assert!(
        text.contains("bootstrap: first\nbootstrap: second\n"),
        "{text}"
    );
    // C3: what Show Log shows from then on is the link's kept log.
    assert_eq!(text, link.read_with(cx, |link, _| link.log()));
    choose(&workbench, PillAction::ShowLog, cx);
    let (again, _) = shown(&workbench, cx);
    assert_eq!(again, text);
}

/// What the tab following the log is woken by, while the connect is still
/// running: a line the connect logs, in the attempt that's running and in
/// a retry's. (The dial can't be left pending while the test runs the
/// executor, so the wake is read from the channel the tab waits on.)
#[gpui::test]
fn a_line_wakes_the_following_tabs_while_the_connect_runs_and_after_a_retry(
    cx: &mut TestAppContext,
) {
    app(cx);
    failing(cx);
    let window = cx.update(|cx| open_window(neon(Path::new(HOST_ROOT)), cx));
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    let woken = link.read_with(cx, |link, _| link.follow());
    let connecting = |cx: &mut VisualTestContext| {
        assert_eq!(
            link.read_with(cx, |link, _| link.pill_state()),
            PillState::Connecting
        );
    };

    // A line, while the first attempt runs.
    let live = link.read_with(cx, |link, _| link.live.clone());
    live.note("first attempt");
    assert!(woken.try_recv().is_ok(), "a line wakes the tab");
    connecting(cx);
    assert!(
        link.read_with(cx, |link, _| link.log())
            .contains("first attempt")
    );

    // The attempt ends, and the user retries.
    cx.update(|window, cx| {
        run_action(&link, PillAction::Cancel, workbench.downgrade(), window, cx)
    });
    draw(cx);
    while woken.try_recv().is_ok() {}
    cx.update(|window, cx| {
        run_action(
            &link,
            PillAction::Reconnect,
            workbench.downgrade(),
            window,
            cx,
        )
    });
    while woken.try_recv().is_ok() {}
    connecting(cx);

    // The retry's lines wake the tab opened before it.
    let retry = link.read_with(cx, |link, _| link.live.clone());
    retry.note("retry");
    assert!(woken.try_recv().is_ok(), "a retry's line wakes the tab");
    assert!(link.read_with(cx, |link, _| link.log()).contains("retry"));
    connecting(cx);

    cx.update(|window, cx| {
        run_action(&link, PillAction::Cancel, workbench.downgrade(), window, cx)
    });
    draw(cx);
}

/// A Show Log tab, opened while the connect is pending, shows each line the
/// connect logs as it's logged, through a retry too, without the connect
/// ending (its dial is dropped unrun: see `stall_dial`).
#[gpui::test]
fn the_tab_follows_the_lines_of_a_pending_connect_and_of_a_retry(cx: &mut TestAppContext) {
    app(cx);
    failing(cx);
    let window = cx.update(|cx| open_window(neon(Path::new(HOST_ROOT)), cx));
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    link.update(cx, |link, _| link.stall_dial());
    let connecting = |cx: &mut VisualTestContext| {
        assert_eq!(
            link.read_with(cx, |link, _| link.pill_state()),
            PillState::Connecting
        );
    };

    link.read_with(cx, |link, _| link.live.clone())
        .note("first");
    cx.update(|window, cx| {
        run_action(
            &link,
            PillAction::ShowLog,
            workbench.downgrade(),
            window,
            cx,
        )
    });
    assert_eq!(shown(&workbench, cx).0, "bootstrap: first\n");
    link.read_with(cx, |link, _| link.live.clone())
        .note("second");
    cx.run_until_parked();
    let (text, read_only) = shown(&workbench, cx);
    assert_eq!(text, "bootstrap: first\nbootstrap: second\n");
    assert!(read_only);
    connecting(cx);

    // A retry: the same tab shows its lines.
    cx.update(|window, cx| {
        run_action(&link, PillAction::Cancel, workbench.downgrade(), window, cx)
    });
    cx.update(|window, cx| {
        run_action(
            &link,
            PillAction::Reconnect,
            workbench.downgrade(),
            window,
            cx,
        )
    });
    link.update(cx, |link, _| link.stall_dial());
    link.read_with(cx, |link, _| link.live.clone())
        .note("retry");
    cx.run_until_parked();
    let (text, _) = shown(&workbench, cx);
    assert!(text.contains("bootstrap: retry\n"), "{text}");
    connecting(cx);
}
