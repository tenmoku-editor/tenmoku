//! Several debug sessions (debugger card D23) in a headless workbench
//! against fe-dap's fake adapter (D8's harness, [`Debug`]): the start's
//! adapter asks for a child session (`startDebugging`), the UI follows one
//! session at a time, `debug.show_session` switches which, and stopping a
//! session stops its children.

use std::path::Path;

use fe_dap::{
    Message, SessionState,
    fake::{CHILD_NAME, Fault, FaultKind, Script, Trigger},
    protocol::{EventMessage, OutputBody, event},
};
use fe_gpui::BreakpointState;
use kiln_l10n::tr;

use super::{
    debug_commands::{Debug, main_path, script, sent_lines, spinning, trusted},
    debug_panel::panel,
};
use crate::{
    Workbench,
    debug_panel::{ConsoleRow, StackRow},
    debug_session::{SessionInfo, commands::SESSION_PICKER},
    debug_toolbar::DRAWN,
    run_widget_debug,
};

/// A line of program output.
fn says(text: &str) -> OutputBody {
    OutputBody {
        category: Some("stdout".into()),
        output: format!("{text}\n"),
        ..Default::default()
    }
}

/// `parent`, its adapter asking for a child once launched, whose program
/// is `child` (both made from the root's script).
fn with_child(
    root: &Path,
    parent: impl FnOnce(Script) -> Script,
    child: impl FnOnce(Script) -> Script,
) -> Script {
    let mut script = parent(script(root));
    script.start_debugging = true;
    script.child = Some(Box::new(child(super::debug_commands::script(root))));
    script
}

fn sessions(debug: &mut Debug) -> Vec<SessionInfo> {
    let debugger = debug.debugger();
    debugger.read_with(debug.cx, |debugger, _| debugger.sessions())
}

/// The session named `name`.
fn session(debug: &mut Debug, name: &str) -> SessionInfo {
    (sessions(debug).into_iter())
        .find(|session| session.name == name)
        .unwrap_or_else(|| panic!("no session {name}"))
}

/// Picks the session named `name` in `debug.show_session`'s picker.
fn pick(debug: &mut Debug, name: &str) {
    debug.run("debug.show_session");
    let workbench = debug.workbench.clone();
    let (id, rows) = debug
        .cx
        .update(|_, cx| workbench.read(cx).debug_command_picker(cx))
        .expect("the session picker shows");
    assert_eq!(id, SESSION_PICKER);
    let ix = (rows.iter())
        .position(|row| row.split(", ").next() == Some(name))
        .unwrap_or_else(|| panic!("no row for {name}: {rows:?}"));
    debug.cx.update(|window, cx| {
        Workbench::confirm_debug_command_picker_row(&workbench, ix, window, cx)
    });
    debug.draw();
}

/// What the window's live region says now. (`tests/debug_session.rs` has
/// the same reader on its own harness, private to that file.)
fn said(debug: &mut Debug) -> String {
    debug.draw();
    let nodes = debug.cx.update(|window, cx| fe_ui::nodes(window, cx));
    let status = (nodes.into_iter().rev())
        .find(|node| node.role == fe_ui::Role::Status)
        .expect("the announcer's Status node");
    (status.states.value)
        .map(|v| v.to_string())
        .unwrap_or_default()
}

/// The adapter's own `terminated`, as a program's end sends it.
fn terminated() -> Message {
    Message::Event(EventMessage::new::<event::Terminated>(
        0,
        &Default::default(),
    ))
}

/// The breakpoint lane's state of row `row` in the active editor.
fn mark(debug: &mut Debug, row: u32) -> Option<BreakpointState> {
    debug.draw();
    let editor = debug.active_editor().expect("an editor");
    editor.read_with(debug.cx, |editor, _| {
        (editor.breakpoint_marks().into_iter())
            .find(|mark| mark.row == row)
            .and_then(|mark| mark.breakpoint)
    })
}

/// What the UI shows of the session it follows: the toolbar's label, the
/// run widget's, the Call Stack's current frame's file and line, and the
/// console's output.
#[derive(Debug, PartialEq)]
struct Shown {
    toolbar: String,
    run_widget: String,
    frame: Option<(String, u32)>,
    console: Vec<String>,
}

fn shown(debug: &mut Debug) -> Shown {
    debug.draw();
    let toolbar = DRAWN.with_borrow(|drawn| drawn.as_ref().map(|drawn| drawn.label.to_string()));
    let debugger = debug.debugger();
    let run_widget = debugger.read_with(debug.cx, |debugger, _| {
        run_widget_debug::session_look(debugger).map(|(label, ..)| label.to_string())
    });
    let panel = panel(debug);
    let (frame, console) = panel.read_with(debug.cx, |panel, cx| {
        let frame = (panel.stack_rows(cx).into_iter()).find_map(|row| match row {
            StackRow::Frame {
                current: true,
                file,
                ..
            } => file,
            _ => None,
        });
        let console = (panel.console_rows().0.into_iter())
            .filter_map(|row| match row {
                ConsoleRow::Output { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        (frame, console)
    });
    Shown {
        toolbar: toolbar.expect("the toolbar shows"),
        run_widget: run_widget.expect("the run widget shows the session"),
        frame,
        console,
    }
}

/// What the UI shows of the session `name`, stopped on `line` (from 1) of
/// `main.rs`, which said `said`.
fn stopped_at(name: &str, line: u32, said: &str) -> Shown {
    let label = tr!(
        "workbench-debug-toolbar-session-stopped-at",
        name = name,
        line = line
    )
    .to_string();
    Shown {
        toolbar: label.clone(),
        run_widget: label,
        frame: Some(("main.rs".to_owned(), line)),
        console: vec![said.to_owned()],
    }
}

/// C2: the start's session stops at its breakpoint, its child on entry;
/// picking either in `debug.show_session` has the toolbar, the run
/// widget, Call Stack and the console follow it.
#[gpui::test]
fn debug_show_session_switches_the_session_the_ui_follows(cx: &mut gpui::TestAppContext) {
    let mut debug = trusted(cx, |root| {
        with_child(
            root,
            |mut parent| {
                parent.output = vec![says("parent says")];
                parent
            },
            |mut child| {
                child.output = vec![says("child says")];
                child.stop_on_entry = true;
                child
            },
        )
    });
    let main = main_path(&debug.root);
    debug.toggle(&main, 2);
    debug.start("main");
    debug.until("both sessions stopped", |debug| {
        let sessions = sessions(debug);
        sessions.len() == 2
            && (sessions.iter()).all(|session| session.state == SessionState::Stopped)
            && debug.stopped_row().is_some()
    });
    let (parent, child) = (session(&mut debug, "main"), session(&mut debug, CHILD_NAME));
    assert_eq!(child.parent, Some(parent.id));
    assert_eq!((parent.depth, child.depth), (0, 1));

    // The picker lists both, the child under its parent, the one followed
    // marked.
    debug.run("debug.show_session");
    let workbench = debug.workbench.clone();
    let (_, rows) = debug
        .cx
        .update(|_, cx| workbench.read(cx).debug_command_picker(cx))
        .unwrap();
    let stopped = tr!("workbench-debug-run-stopped").to_string();
    let current = tr!("workbench-debug-session-followed").to_string();
    let followed = |session: &SessionInfo| match session.focused {
        true => format!("{}, {stopped}, {current}", session.name),
        false => format!("{}, {stopped}", session.name),
    };
    let want: Vec<gpui::SharedString> = vec![followed(&parent).into(), followed(&child).into()];
    assert_eq!(rows, want);

    pick(&mut debug, CHILD_NAME);
    let debugger = debug.debugger();
    let followed = debugger.read_with(debug.cx, |debugger, _| debugger.session_id());
    assert_eq!(followed, Some(child.id));
    debug.until("the child's stop shown", |debug| {
        shown(debug) == stopped_at(CHILD_NAME, 1, "child says")
    });
    assert!(session(&mut debug, CHILD_NAME).focused);
    // The switch is said.
    let stopped_line_1 = tr!("workbench-debug-stopped-at-line", line = 1).to_string();
    assert_eq!(said(&mut debug), stopped_line_1);
    // Its stop's file opens at its line.
    debug.until("the child's line", |debug| {
        debug.caret() == Some((main.clone(), 0))
    });

    pick(&mut debug, "main");
    debug.until("the parent's stop shown", |debug| {
        shown(debug) == stopped_at("main", 3, "parent says")
    });
    debug.until("the parent's line", |debug| {
        debug.caret() == Some((main.clone(), 2))
    });
    let stopped_line_3 = tr!("workbench-debug-stopped-at-line", line = 3).to_string();
    assert_eq!(said(&mut debug), stopped_line_3);

    // And back: the child's console kept its output.
    pick(&mut debug, CHILD_NAME);
    debug.until("the child's stop shown again", |debug| {
        shown(debug) == stopped_at(CHILD_NAME, 1, "child says")
    });
}

/// C3: `debug.stop` on the start's session stops its child too.
#[gpui::test]
fn stopping_a_parent_stops_its_children(cx: &mut gpui::TestAppContext) {
    let mut debug = trusted(cx, |root| with_child(root, spinning, spinning));
    debug.start("main");
    debug.until("both sessions running", |debug| {
        let sessions = sessions(debug);
        sessions.len() == 2
            && (sessions.iter()).all(|session| session.state == SessionState::Running)
    });
    let (parent, child) = (debug.fake(0), debug.fake(1));
    let followed = session(&mut debug, "main");
    assert!(followed.focused);

    debug.run("debug.stop");
    debug.until("both ended", |debug| {
        let debugger = debug.debugger();
        let active = debugger.read_with(debug.cx, |debugger, _| debugger.is_active());
        !active
            && sessions(debug)
                .iter()
                .all(|session| session.state.is_ended())
    });
    for fake in [&parent, &child] {
        fake.wait_until("terminate", |received, _| {
            (received.iter()).any(|message| {
                matches!(message, fe_dap::Message::Request(r) if r.command == "terminate")
            })
        });
    }
    // The child went once it ended; the start's session stays, ended.
    let left = sessions(&mut debug);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].name, "main");
}

/// A child that stops while its parent runs (js-debug's: the parent is
/// the launcher) has the UI follow it; stopping it leaves the parent
/// running, followed again.
#[gpui::test]
fn a_child_stopping_while_its_parent_runs_is_followed(cx: &mut gpui::TestAppContext) {
    let mut debug = trusted(cx, |root| {
        with_child(root, spinning, |mut child| {
            child.stop_on_entry = true;
            spinning(child)
        })
    });
    debug.start("main");
    debug.wait_stop_at(0);
    let child = session(&mut debug, CHILD_NAME);
    assert!(child.focused);
    let debugger = debug.debugger();
    let configuration = debugger.read_with(debug.cx, |debugger, _| {
        debugger.configuration().map(str::to_owned)
    });
    assert_eq!(configuration.as_deref(), Some(CHILD_NAME));

    debug.run("debug.stop");
    debug.until("the parent followed again", |debug| {
        let sessions = sessions(debug);
        sessions.len() == 1 && sessions[0].focused && sessions[0].state == SessionState::Running
    });
    let debugger = debug.debugger();
    let active = debugger.read_with(debug.cx, |debugger, _| debugger.is_active());
    assert!(active);
    let parent = debug.fake(0);
    assert!(
        !parent
            .commands()
            .iter()
            .any(|command| command == "terminate")
    );
}

/// Review F1: a grandchild still stopping when its parent, a child, has
/// ended and gone hands the UI to the start's session, its parent from
/// then on, not to the one that went.
#[gpui::test]
fn a_grandchild_outliving_its_parent_hands_the_ui_to_the_start(cx: &mut gpui::TestAppContext) {
    let mut debug = trusted(cx, |root| {
        with_child(root, spinning, |child| {
            let mut child = spinning(child);
            child.start_debugging = true;
            let mut grandchild = spinning(super::debug_commands::script(root));
            grandchild.stop_on_entry = true;
            // It takes TERMINATED_GRACE to stop.
            grandchild.faults = vec![Fault::new("terminate", FaultKind::Unanswered)];
            child.child = Some(Box::new(grandchild));
            child
        })
    });
    debug.start("main");
    debug.wait_stop_at(0);
    let listed = sessions(&mut debug);
    let depths: Vec<usize> = listed.iter().map(|session| session.depth).collect();
    assert_eq!(depths, [0, 1, 2]);
    let (root, grandchild) = (listed[0].id, listed[2].id);
    assert!(listed[2].focused);

    // The child ends on its own; its child is stopped, and goes later.
    debug.fake(1).send(terminated());
    debug.until("the child gone", |debug| sessions(debug).len() == 2);
    let left = sessions(&mut debug);
    assert_eq!(left[1].id, grandchild);
    assert_eq!(left[1].parent, Some(root));
    debug.until("the grandchild gone", |debug| sessions(debug).len() == 1);
    let left = sessions(&mut debug);
    assert!(left[0].focused, "{left:?}");
    assert_eq!(left[0].state, SessionState::Running);
    let debugger = debug.debugger();
    let active = debugger.read_with(debug.cx, |debugger, _| debugger.is_active());
    assert!(active);
}

/// Review F2: a breakpoint change the followed session hasn't answered
/// is answered, once switched, by the other session's reply to the same
/// change, though the two have sent different numbers of times.
#[gpui::test]
fn a_switch_answers_the_gutters_wait_with_the_followed_sessions_reply(
    cx: &mut gpui::TestAppContext,
) {
    let mut debug = trusted(cx, |root| {
        with_child(
            root,
            |mut parent| {
                // Its configuration's, run to cursor's and the one taking
                // that out are answered; the next is held.
                parent.faults = vec![
                    Fault::new("setBreakpoints", FaultKind::ReplyAfter(Trigger::Manual)).nth(4),
                ];
                parent
            },
            |mut child| {
                child.stop_on_entry = true;
                child
            },
        )
    });
    let main = main_path(&debug.root);
    debug.toggle(&main, 2);
    debug.start("main");
    debug.until("both sessions stopped", |debug| {
        let sessions = sessions(debug);
        sessions.len() == 2
            && (sessions.iter()).all(|session| session.state == SessionState::Stopped)
    });
    pick(&mut debug, "main");
    debug.wait_stop_at(2);
    debug.until("the parent's line", |debug| {
        debug.caret() == Some((main.clone(), 2))
    });
    // The parent sends twice more than the child: run to cursor's
    // breakpoint, then without it.
    let editor = debug.active_editor().unwrap();
    debug.caret_to(&editor, 4);
    debug.run("debug.run_to_cursor");
    debug.wait_stop_at(4);
    let parent = debug.fake(0);
    debug.until("the one-shot taken out", |_| {
        sent_lines(&parent, &main).len() == 3
    });

    // Both sessions are sent row 3's breakpoint; only the child answers.
    debug.toggle(&main, 3);
    let child = debug.fake(1);
    debug.until("the child's answer", |_| {
        sent_lines(&child, &main).len() == 2
    });
    debug.until("the parent's send", |_| {
        sent_lines(&parent, &main).len() == 4
    });
    assert_eq!(
        mark(&mut debug, 3),
        Some(BreakpointState::Unverified { message: None })
    );

    pick(&mut debug, CHILD_NAME);
    debug.until("the child's verification", |debug| {
        mark(debug, 3) == Some(BreakpointState::Enabled)
    });
}

/// Review F4: a child that ends takes its console's entries with it,
/// whether it was followed or only put its output away.
#[gpui::test]
fn an_ended_childs_console_goes(cx: &mut gpui::TestAppContext) {
    let mut debug = trusted(cx, |root| {
        with_child(root, spinning, |mut child| {
            child.output = vec![says("child says")];
            spinning(child)
        })
    });
    debug.start("main");
    debug.until("both sessions running", |debug| {
        let sessions = sessions(debug);
        sessions.len() == 2
            && (sessions.iter()).all(|session| session.state == SessionState::Running)
    });
    let child = session(&mut debug, CHILD_NAME);
    let panel = panel(&mut debug);
    debug.until("the child's output put away", |debug| {
        panel.read_with(debug.cx, |panel, _| panel.console_put_away()) == [child.id]
    });
    debug.fake(1).send(terminated());
    debug.until("the child gone", |debug| sessions(debug).len() == 1);
    let put_away = panel.read_with(debug.cx, |panel, _| panel.console_put_away());
    assert!(put_away.is_empty(), "{put_away:?}");
}
