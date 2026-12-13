//! The Ports tab (design § 6): a remote window's bottom panel has it, a
//! local one's doesn't; its rows' columns, dimmed detected ports, row
//! actions and empty state; Forward a Port…, the pill's count and its
//! Forwarded Ports item, over an in-process session. A run's declared
//! ports, its start and end told to the tab, over a stand-in forwarder.

#![cfg(unix)]

use std::{
    cell::Cell,
    net::SocketAddr,
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex},
};

use fe_remote_proto::{Bind, Listening};
use gpui::{AppContext as _, ClipboardItem, Entity, TestAppContext, VisualTestContext, px};
use kiln_shell::{DockView as _, PanelId};

use super::{
    free_port, open,
    remote_window::{HOST_ROOT, Served, app, choose, draw, neon, window_on},
};
use crate::{
    Launch, Pill, PillAction, PillState, PortRow, PortSource, Workbench,
    ports_panel::{self, EMPTY_SELECTOR, PANEL, PortsPanel, RowAction, parse_port},
    remote_ports::RemotePorts,
    remote_window::{RemoteLink, link_of},
};

/// A remote window on `neon`, connected over an in-process session.
struct Remote {
    workbench: Entity<Workbench>,
    link: Entity<RemoteLink>,
    cx: VisualTestContext,
    _served: Served,
}

fn remote(cx: &mut TestAppContext) -> Remote {
    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    let (workbench, mut cx) = window_on(&neon(Path::new(HOST_ROOT)), cx);
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = cx.update(|_, cx| link_of(&host, cx)).unwrap();
    Remote {
        workbench,
        link,
        cx,
        _served: served,
    }
}

impl Remote {
    fn panel(&mut self) -> Entity<PortsPanel> {
        self.workbench.read_with(&self.cx, |workbench, _| {
            workbench.ports_panel().expect("a Ports tab").clone()
        })
    }

    /// Shows the Ports tab, as Forwarded Ports does, and draws it.
    fn show(&mut self) -> Entity<PortsPanel> {
        let workbench = self.workbench.clone();
        self.cx.update(|window, cx| {
            workbench.update(cx, |workbench, cx| workbench.show_ports(window, cx))
        });
        draw(&mut self.cx);
        self.panel()
    }

    /// Has the tab show `rows` in place of the connection's.
    fn show_rows(&mut self, rows: Vec<PortRow>) -> Entity<PortsPanel> {
        let location = neon(Path::new(HOST_ROOT));
        self.cx
            .update(|_, cx| crate::show_remote_ports(&location, rows, cx));
        self.show()
    }

    fn rows(&mut self) -> Vec<PortRow> {
        let panel = self.panel();
        panel.read_with(&self.cx, |panel, cx| panel.rows(cx).to_vec())
    }

    /// Types `text` in Forward a Port…'s field and presses Enter.
    fn forward(&mut self, text: &str) -> bool {
        let panel = self.show();
        let forwarded = self.cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open_field(window, cx);
                panel.submit(text, window, cx)
            })
        });
        draw(&mut self.cx);
        forwarded
    }

    fn act(&mut self, port: u16, action: RowAction) {
        let panel = self.show();
        self.cx
            .update(|window, cx| panel.update(cx, |panel, cx| panel.act(port, action, window, cx)));
        draw(&mut self.cx);
    }

    /// The pill's label.
    fn pill(&mut self) -> String {
        self.link.read_with(&self.cx, |link, _| {
            let state = link.pill_state();
            Pill {
                host: "neon",
                state: &state,
            }
            .label()
            .to_string()
        })
    }
}

/// A forward of 5173 that moved to 5174, node's; one of `remote.ports`; and
/// a port only heard of.
fn three_rows() -> Vec<PortRow> {
    vec![
        PortRow {
            port: 3000,
            local: Some(3000),
            requested: 3000,
            process: None,
            pid: None,
            source: PortSource::Settings,
        },
        PortRow {
            port: 5173,
            local: Some(5174),
            requested: 5173,
            process: Some("node".into()),
            pid: Some(4242),
            source: PortSource::Detected,
        },
        PortRow {
            port: 8080,
            local: None,
            requested: 8080,
            process: Some("python3".into()),
            pid: Some(77),
            source: PortSource::Detected,
        },
    ]
}

fn bottom_tabs(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<PanelId> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.terminal_dock().read(cx).dock().panel_ids()
    })
}

#[gpui::test]
fn a_remote_windows_bottom_panel_has_a_ports_tab(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    assert!(bottom_tabs(&s.workbench, &mut s.cx).contains(&PanelId(PANEL)));
}

#[gpui::test]
fn a_local_windows_bottom_panel_has_no_ports_tab(cx: &mut TestAppContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = open(cx, launch);
    assert!(!bottom_tabs(&workbench, cx).contains(&PanelId(PANEL)));
    assert!(workbench.read_with(cx, |workbench, _| workbench.ports_panel().is_none()));
}

#[gpui::test]
fn each_row_shows_port_local_address_process_and_source(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    s.show_rows(three_rows());
    let cells: Vec<[String; 4]> = (s.rows().iter())
        .map(|row| row.cells().map(|cell| cell.to_string()))
        .collect();
    assert_eq!(
        cells,
        [
            ["3000", "localhost:3000", "", "Settings"],
            ["5173", "localhost:5174", "node (4242)", "Detected"],
            ["8080", "", "python3 (77)", "Detected"],
        ]
    );
    for ix in 0..3 {
        let selector = ports_panel::row_selector(ix).leak();
        assert!(s.cx.debug_bounds(selector).is_some(), "row {ix} is drawn");
    }
}

#[gpui::test]
fn a_moved_forward_says_its_port_was_in_use(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    s.show_rows(three_rows());
    let notes: Vec<Option<String>> = (s.rows().iter())
        .map(|row| row.note().map(|note| note.to_string()))
        .collect();
    assert_eq!(notes, [None, Some("5173 was in use".into()), None]);
}

#[gpui::test]
fn a_detected_port_that_isnt_forwarded_is_dimmed(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let panel = s.show_rows(three_rows());
    let dim: Vec<Option<bool>> = panel.read_with(&s.cx, |panel, cx| {
        (0..3).map(|ix| panel.drawn_dim(ix, cx)).collect()
    });
    assert_eq!(dim, [Some(false), Some(false), Some(true)]);
}

#[gpui::test]
fn forwards_and_detected_ports_have_their_row_actions(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    s.show_rows(three_rows());
    let actions: Vec<Vec<RowAction>> = s.rows().iter().map(PortRow::actions).collect();
    use RowAction::*;
    let forward = vec![OpenInBrowser, CopyAddress, StopForwarding];
    assert_eq!(
        actions,
        [forward.clone(), forward, vec![OpenInBrowser, Forward]]
    );
    for (ix, row) in actions.iter().enumerate() {
        for action in row {
            let selector = format!("icon-button:{}", action.id(ix)).leak();
            assert!(
                s.cx.debug_bounds(selector).is_some(),
                "{action:?} in row {ix}"
            );
        }
    }
}

#[gpui::test]
fn copy_address_copies_the_local_address(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    s.show_rows(three_rows());
    s.act(5173, RowAction::CopyAddress);
    let copied = s.cx.update(|_, cx| cx.read_from_clipboard());
    assert_eq!(
        copied,
        Some(ClipboardItem::new_string("localhost:5174".into()))
    );
}

#[gpui::test]
fn with_no_ports_the_tab_says_so(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    s.show();
    assert!(s.rows().is_empty());
    assert!(s.cx.debug_bounds(EMPTY_SELECTOR).is_some());
}

#[test]
fn forward_a_port_takes_a_port_or_the_hosts_and_a_local_one() {
    assert_eq!(parse_port("3000"), Some((3000, 3000)));
    assert_eq!(parse_port(" 3000:13000 "), Some((3000, 13000)));
    for bad in ["", "0", "70000", "3000:", "web", "3000:x"] {
        assert_eq!(parse_port(bad), None, "{bad:?}");
    }
}

#[gpui::test]
fn forward_a_port_keeps_its_field_open_on_a_bad_port(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    assert!(!s.forward("web"));
    let panel = s.panel();
    let (open, error) = panel.read_with(&s.cx, |panel, _| {
        (
            panel.field().is_some(),
            panel.error().map(|e| e.to_string()),
        )
    });
    assert!(open);
    assert!(error.is_some_and(|error| error.contains("3000:13000")));
    assert!(s.cx.debug_bounds(ports_panel::ERROR_SELECTOR).is_some());
}

#[gpui::test]
fn forwarded_ports_are_listed_and_counted_on_the_pill(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    assert_eq!(s.pill(), "neon");
    let (same, host, local) = (free_port(), free_port(), free_port());
    assert!(s.forward(&same.to_string()));
    assert!(s.forward(&format!("{host}:{local}")));
    // Each at the local port asked for, or the next free one if another
    // program took it meanwhile: listening, either way.
    let mut rows: Vec<(u16, u16, bool, PortSource)> = (s.rows().iter())
        .map(|row| (row.port, row.requested, row.forwarded(), row.source.clone()))
        .collect();
    rows.sort_unstable_by_key(|row| row.0);
    let mut expected = vec![
        (same, same, true, PortSource::Added),
        (host, local, true, PortSource::Added),
    ];
    expected.sort_unstable_by_key(|row| row.0);
    assert_eq!(rows, expected);
    assert_eq!(s.pill(), "neon · 2");
}

#[gpui::test]
fn stop_forwarding_takes_a_forward_away(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let port = free_port();
    assert!(s.forward(&port.to_string()));
    assert_eq!(s.rows().len(), 1);
    s.act(port, RowAction::StopForwarding);
    assert!(s.rows().is_empty());
    assert_eq!(s.pill(), "neon");
}

#[gpui::test]
fn the_pills_forwarded_ports_item_opens_the_ports_tab(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let workbench = s.workbench.clone();
    let state = s.link.read_with(&s.cx, |link, _| link.pill_state());
    assert!(matches!(state, PillState::Connected { .. }));
    choose(&workbench, PillAction::ForwardedPorts(0), &mut s.cx);
    let panel = s.panel();
    let (shown, focused) = s.cx.update(|window, cx| {
        let shown = (workbench.read(cx).terminal_dock().read(cx).dock()).is_shown(PanelId(PANEL));
        let focus = gpui::Focusable::focus_handle(panel.read(cx), cx);
        (shown, focus.contains_focused(window, cx))
    });
    assert!(shown, "the Ports tab shows");
    assert!(focused, "the Ports tab has focus");
}

#[gpui::test]
fn forward_a_port_with_no_connection_keeps_its_field_and_says_why(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    s.link.update(&mut s.cx, |link, cx| link.disconnect(cx));
    draw(&mut s.cx);
    assert!(!s.forward("3000"));
    let panel = s.panel();
    let (open, error) = panel.read_with(&s.cx, |panel, _| {
        (
            panel.field().is_some(),
            panel.error().map(|e| e.to_string()),
        )
    });
    assert!(open, "the field keeps what was typed");
    assert!(error.is_some_and(|error| error.contains("Not connected to neon")));
    // A row's Forward says so too.
    s.show_rows(three_rows());
    s.act(8080, RowAction::Forward);
    let error = panel.read_with(&s.cx, |panel, _| panel.error().map(|e| e.to_string()));
    assert!(error.is_some_and(|error| error.contains("Not connected to neon")));
}

#[gpui::test]
fn with_its_field_focused_the_tab_is_the_bottom_panels_to_resize_and_hide(cx: &mut TestAppContext) {
    let mut s = remote(cx);
    let panel = s.show();
    s.cx.update(|window, cx| panel.update(cx, |panel, cx| panel.open_field(window, cx)));
    draw(&mut s.cx);
    let workbench = s.workbench.clone();
    let field = panel
        .read_with(&s.cx, |panel, _| panel.field().cloned())
        .unwrap();
    let in_field = s.cx.update(|window, cx| {
        gpui::Focusable::focus_handle(field.read(cx), cx).contains_focused(window, cx)
    });
    assert!(in_field);
    let bottom =
        s.cx.update(|window, cx| workbench.read(cx).bottom_panel_focused(window, cx));
    assert!(bottom, "the field is the bottom panel's");
    let size = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            let bottom = workbench.terminal_dock().read(cx).dock().current_size();
            let sidebar = workbench.dock().read(cx).state().current_size();
            (bottom, sidebar)
        })
    };
    let before = size(&mut s.cx);
    s.cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.resize_focused_dock(px(20.), window, cx)
        })
    });
    draw(&mut s.cx);
    let after = size(&mut s.cx);
    assert!(
        after.0 > before.0 && after.1 == before.1,
        "{before:?} {after:?}"
    );
    s.cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.hide_bottom_tool(PanelId(PANEL), window, cx)
        })
    });
    draw(&mut s.cx);
    let editor = s.cx.update(|window, cx| {
        gpui::Focusable::focus_handle(workbench.read(cx), cx).is_focused(window)
    });
    assert!(editor, "hiding the tab gives the editor focus");
}

/// Ports offered over a stand-in forwarder, which forwards each at its own
/// port and records the ports stopped, with what the tab is told.
struct Offered {
    ports: Entity<RemotePorts>,
    report: async_channel::Sender<Vec<Listening>>,
    stopped: Arc<Mutex<Vec<u16>>>,
    /// How many times the tab was told of a change.
    told: Rc<Cell<usize>>,
    _told: gpui::Subscription,
}

fn offered(cx: &mut TestAppContext) -> Offered {
    let (report, reports) = async_channel::unbounded();
    let forward = Arc::new(|port: u16, _: u16| Ok(SocketAddr::from(([127, 0, 0, 1], port))));
    let stopped: Arc<Mutex<Vec<u16>>> = Arc::default();
    let stops = stopped.clone();
    let stop = Arc::new(move |port: u16| stops.lock().unwrap().push(port));
    let ports = cx.update(|cx| {
        cx.new(|cx| {
            let nowhere = gpui::WeakEntity::new_invalid();
            RemotePorts::new("neon".into(), nowhere, reports, forward, stop, cx)
        })
    });
    let told = Rc::new(Cell::new(0));
    let counted = told.clone();
    let observed = cx.update(|cx| cx.observe(&ports, move |_, _| counted.set(counted.get() + 1)));
    Offered {
        ports,
        report,
        stopped,
        told,
        _told: observed,
    }
}

impl Offered {
    /// The tab's row of a forward of `port` that isn't the user's.
    fn row(&self, port: u16, cx: &mut TestAppContext) -> PortRow {
        let forwarded = PortRow {
            port,
            local: Some(port),
            requested: port,
            process: None,
            pid: None,
            source: PortSource::Added,
        };
        let rows = self
            .ports
            .read_with(cx, |ports, _| ports.rows(vec![forwarded]));
        rows.into_iter().next().expect("its row")
    }

    fn source(&self, port: u16, cx: &mut TestAppContext) -> PortSource {
        self.row(port, cx).source
    }
}

#[gpui::test]
fn a_runs_declaration_and_its_end_are_told_to_the_tab(cx: &mut TestAppContext) {
    let s = offered(cx);
    s.report
        .try_send(vec![Listening {
            port: 4000,
            bind: Bind::Loopback,
            pid: 7,
            process: None,
        }])
        .unwrap();
    cx.run_until_parked();
    assert_eq!(s.source(4000, cx), PortSource::Detected);
    let told = s.told.get();
    let run = s
        .ports
        .update(cx, |ports, cx| ports.declare("dev", [(4000, 4000)], cx));
    cx.run_until_parked();
    assert!(s.told.get() > told, "the declaration is told");
    assert_eq!(s.source(4000, cx), PortSource::Task("dev".into()));
    let [.., source] = s.row(4000, cx).cells().map(|cell| cell.to_string());
    assert_eq!(source, "Task \"dev\"");
    // The report doesn't change as the run ends: the end itself is told.
    let told = s.told.get();
    drop(run);
    cx.run_until_parked();
    assert!(s.told.get() > told, "the run's end is told");
    assert_eq!(*s.stopped.lock().unwrap(), [4000]);
}

/// The command `keys` run in `stack` under the default macOS keymap, if
/// any; a chord left pending runs what the chord timer would.
fn bound_in(keys: &str, stack: &fe_command::ContextStack) -> Option<String> {
    use fe_keymap::{KeyOutcome, KeySequence, KeymapStore, Matcher};
    let store = KeymapStore::load(
        fe_keymap::DEFAULT_MACOS,
        None,
        Some(crate::command_catalog()),
    );
    let mut matcher = Matcher::new(store.keymap().clone());
    let keys = KeySequence::parse(keys).unwrap();
    let (last, first) = keys.keystrokes().split_last().unwrap();
    for keystroke in first {
        if matcher.push(*keystroke, stack) != KeyOutcome::Pending {
            return None;
        }
    }
    let outcome = match matcher.push(*last, stack) {
        KeyOutcome::Pending => matcher.flush(),
        outcome => outcome,
    };
    match outcome {
        KeyOutcome::Dispatch(invocation) => Some(invocation.command.as_str().to_owned()),
        _ => None,
    }
}

#[test]
fn with_vim_on_the_dock_keys_leave_the_tab_but_not_its_field() {
    use fe_command::{ContextFrame, ContextStack};
    let tab = || {
        let frame = ContextFrame::new(ports_panel::KEY_CONTEXT).flag("vim");
        ContextStack::new()
            .with(ContextFrame::new(crate::KEY_CONTEXT))
            .with(frame)
    };
    let field = tab().with(ContextFrame::new("text_input"));
    for (keys, command) in [
        ("escape", "dock.focus_editor"),
        ("ctrl-w w", "dock.focus_editor"),
        ("ctrl-w k", "dock.focus_up"),
        ("ctrl-k", "dock.focus_up"),
        ("ctrl-l", "dock.focus_right"),
    ] {
        assert_eq!(bound_in(keys, &tab()).as_deref(), Some(command), "{keys}");
        let typed = bound_in(keys, &field);
        let dock = typed
            .as_deref()
            .is_some_and(|got| got.starts_with("dock.focus_"));
        assert!(!dock, "{keys} in the field ran {typed:?}");
    }
}
