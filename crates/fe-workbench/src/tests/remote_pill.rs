//! The remote pill (design § 4): left of project ▾ in a remote window's
//! title bar, none in a local one, and each of the seven states with its
//! label, glyph, colour, tooltip, menu and accessible name, driven through
//! a window's connection over an in-process session.

#![cfg(unix)]

use std::{path::Path, time::Duration};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px};

use super::remote_window::{HOST_ROOT, Served, app, draw, neon, window_on};
use crate::{
    Pill, PillAction, PillState, Workbench,
    remote_pill::{Glyph, PILL_ID, PROGRESS_ID, RemotePill, Tone},
    remote_window::pill_entity,
    title_bar::{DRAWN, LAST_TOOLTIP},
};

/// A state, with what design § 4 has the pill show for `neon`: its label,
/// glyph, tone, tooltip, accessible name and menu.
type Row = (
    PillState,
    &'static str,
    Glyph,
    Tone,
    &'static str,
    &'static str,
    Vec<PillAction>,
);

/// Each state's [`Row`].
fn table() -> Vec<Row> {
    use PillAction::*;
    let ms = |ms| Some(Duration::from_millis(ms));
    vec![
        (
            PillState::Connecting,
            "neon",
            Glyph::Spinner,
            Tone::Neutral,
            "Connecting to neon…",
            "Remote: neon, connecting",
            vec![Cancel, ShowLog],
        ),
        (
            PillState::Installing { percent: Some(60) },
            "neon",
            Glyph::Spinner,
            Tone::Neutral,
            "Installing tenmoku-server… 60%",
            "Remote: neon, installing the server, 60 percent",
            vec![Cancel, ShowLog],
        ),
        (
            PillState::Connected {
                rtt: ms(34),
                ports: 0,
            },
            "neon",
            Glyph::Server,
            Tone::Neutral,
            "Connected to neon · 34 ms",
            "Remote: neon, connected, 34 milliseconds",
            vec![Disconnect, ForwardedPorts(0), ShowLog, CloseWindow],
        ),
        (
            PillState::Connected {
                rtt: ms(34),
                ports: 2,
            },
            "neon · 2",
            Glyph::Server,
            Tone::Neutral,
            "Connected to neon · 34 ms · 2 forwarded ports",
            "Remote: neon, connected, 34 milliseconds, 2 forwarded ports",
            vec![Disconnect, ForwardedPorts(2), ShowLog, CloseWindow],
        ),
        (
            PillState::Reconnecting {
                attempt: 3,
                next_in: Duration::from_secs(8),
            },
            "neon",
            Glyph::Spinner,
            Tone::Warning,
            "Lost connection to neon. Reconnecting (attempt 3, next in 8 s).",
            "Remote: neon, reconnecting",
            vec![ReconnectNow, Disconnect, ShowLog],
        ),
        (
            PillState::Disconnected,
            "neon",
            Glyph::Disconnected,
            Tone::Error,
            "Disconnected from neon. Your edits are kept.",
            "Remote: neon, disconnected",
            vec![Reconnect, ShowLog, CloseWindow],
        ),
        (
            PillState::NeedsSignIn,
            "neon",
            Glyph::Key,
            Tone::Warning,
            "neon is waiting for you to sign in.",
            "Remote: neon, waiting for sign-in",
            vec![SignIn, Disconnect],
        ),
    ]
}

fn plain(text: impl AsRef<str>) -> String {
    kiln_l10n::strip_isolates(text.as_ref()).into_owned()
}

/// A connected remote window on `neon`, drawn.
fn opened(cx: &mut TestAppContext) -> (Served, Entity<Workbench>, VisualTestContext) {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, vcx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    (served, workbench, vcx)
}

fn pill(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<RemotePill> {
    let id = workbench.entity_id();
    cx.update(|_, cx| pill_entity(id, cx))
        .expect("a remote window's pill")
}

/// Puts the window's connection in `state`, as the link reports it.
fn set(pill: &Entity<RemotePill>, state: PillState, cx: &mut VisualTestContext) {
    let link = pill.read_with(cx, |pill, _| pill.link().clone());
    link.update(cx, |link, cx| link.set_state(state, cx));
    draw(cx);
}

/// The pill's tooltip, hovered.
fn tooltip(cx: &mut VisualTestContext) -> String {
    cx.simulate_mouse_move(point(px(600.), px(300.)), None, Modifiers::none());
    draw(cx);
    LAST_TOOLTIP.with_borrow_mut(Option::take);
    let at = cx.debug_bounds(PILL_ID).expect("the pill").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(600));
    draw(cx);
    let tip = LAST_TOOLTIP
        .with_borrow_mut(Option::take)
        .expect("a tooltip");
    plain(tip)
}

#[test]
fn each_state_reads_as_the_design_has_it() {
    for (state, label, glyph, tone, tip, name, _) in table() {
        let pill = Pill {
            host: "neon",
            state: &state,
        };
        assert_eq!(plain(pill.label()), label, "{state:?}");
        assert_eq!(pill.glyph(), glyph, "{state:?}");
        assert_eq!(pill.tone(), tone, "{state:?}");
        assert_eq!(plain(pill.tooltip()), tip, "{state:?}");
        assert_eq!(plain(pill.name()), name, "{state:?}");
    }
}

#[test]
fn each_state_has_its_menu() {
    for (state, .., menu) in table() {
        let pill = Pill {
            host: "neon",
            state: &state,
        };
        assert_eq!(pill.menu(), menu, "{state:?}");
    }
    // The Ports tab is phase 10's.
    assert!(!PillAction::ForwardedPorts(2).enabled());
    assert_eq!(
        plain(PillAction::ForwardedPorts(2).title()),
        "Forwarded Ports (2)"
    );
}

#[gpui::test]
fn the_pill_sits_left_of_the_project_widget(cx: &mut TestAppContext) {
    let (_served, _workbench, mut vcx) = opened(cx);
    let cx = &mut vcx;
    let drawn: Vec<_> = DRAWN.with_borrow(|drawn| drawn.iter().map(|(id, _)| *id).collect());
    let at = |id| drawn.iter().position(|drawn| *drawn == id).expect(id);
    assert_eq!(at(PILL_ID) + 1, at("title-project"), "{drawn:?}");
    let pill = cx.debug_bounds(PILL_ID).expect("the pill");
    let project = cx.debug_bounds("title-project").expect("project ▾");
    assert!(pill.right() <= project.left(), "{pill:?} {project:?}");
    assert_eq!(pill.size.height, px(20.));
}

#[gpui::test]
fn a_local_window_has_no_pill(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = super::open_root(cx, dir.path());
    workbench.update(cx, |workbench, cx| workbench.set_title_bar(true, cx));
    draw(cx);
    assert!(cx.debug_bounds("title-project").is_some());
    assert_eq!(cx.debug_bounds(PILL_ID), None);
}

#[gpui::test]
fn a_connection_drives_the_pill_through_every_state(cx: &mut TestAppContext) {
    let (_served, workbench, mut vcx) = opened(cx);
    let cx = &mut vcx;
    let pill = pill(&workbench, cx);
    for (state, _, _, _, tip, name, menu) in table() {
        set(&pill, state.clone(), cx);
        let drawn = DRAWN.with_borrow(|drawn| {
            (drawn.iter())
                .find(|(id, _)| *id == PILL_ID)
                .map(|(_, name)| plain(name))
        });
        // The heartbeat's round trip is the session's: none here, so the
        // state's own shows.
        assert_eq!(drawn.as_deref(), Some(name), "{state:?}");
        assert_eq!(tooltip(cx), tip, "{state:?}");
        let progress = cx.debug_bounds(PROGRESS_ID).is_some();
        assert_eq!(
            progress,
            matches!(state, PillState::Installing { .. }),
            "{state:?}"
        );
        cx.update(|window, cx| pill.update(cx, |pill, cx| pill.toggle_menu(window, cx)));
        draw(cx);
        let items = pill.read_with(cx, |pill, _| pill.menu_items().map(<[_]>::to_vec));
        assert_eq!(items, Some(menu), "{state:?}");
        cx.update(|window, cx| pill.update(cx, |pill, cx| pill.toggle_menu(window, cx)));
        draw(cx);
    }
}

#[gpui::test]
fn each_change_of_state_is_announced_once(cx: &mut TestAppContext) {
    let (_served, workbench, mut vcx) = opened(cx);
    let cx = &mut vcx;
    let pill = pill(&workbench, cx);
    let said = |cx: &mut VisualTestContext| {
        pill.read_with(cx, |pill, _| {
            pill.said().iter().map(plain).collect::<Vec<_>>()
        })
    };
    let before = said(cx).len();
    let reconnecting = |attempt| PillState::Reconnecting {
        attempt,
        next_in: Duration::from_secs(8),
    };
    set(&pill, reconnecting(1), cx);
    // The same state again, a later attempt: nothing new to say.
    set(&pill, reconnecting(2), cx);
    set(&pill, PillState::Disconnected, cx);
    assert_eq!(
        said(cx)[before..],
        ["Remote: neon, reconnecting", "Remote: neon, disconnected"]
    );
}

#[gpui::test]
fn installing_with_no_known_percentage_still_underlines_the_pill(cx: &mut TestAppContext) {
    let (_served, workbench, mut vcx) = opened(cx);
    let cx = &mut vcx;
    let pill = pill(&workbench, cx);
    set(&pill, PillState::Installing { percent: None }, cx);
    let line = cx.debug_bounds(PROGRESS_ID).expect("an underline");
    let whole = cx.debug_bounds(PILL_ID).expect("the pill");
    assert_eq!(line.size.width, whole.size.width, "across the whole pill");
}

#[gpui::test]
fn without_a_unified_title_bar_the_menu_bars_row_has_the_pill(cx: &mut TestAppContext) {
    let (_served, workbench, mut vcx) = opened(cx);
    let cx = &mut vcx;
    // As on Linux: the in-window menu bar, and no unified title bar.
    workbench.update(cx, |workbench, cx| {
        workbench.set_title_bar(false, cx);
        workbench.set_menu_bar(true, cx);
    });
    draw(cx);
    assert_eq!(cx.debug_bounds("title-project"), None, "no unified bar");
    let pill = cx.debug_bounds(PILL_ID).expect("the pill");
    assert!(
        pill.bottom() <= fe_ui::MENU_BAR_HEIGHT,
        "{pill:?} in the top row"
    );
    let menu = cx.debug_bounds("window-drag").expect("the row");
    assert!(pill.right() <= menu.left(), "{pill:?} before {menu:?}");
}
