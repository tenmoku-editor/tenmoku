//! The Lean Goals panel over a fake `lean` server.

use std::sync::Arc;
use std::time::Duration;

use fe_config::settings::{LspServerSettings, Settings, SettingsEvent};
use fe_gpui::EditorView;
use fe_lsp::fake::{InitializeReply, Record, Reply, Script, Scripted, initialize_result};
use fe_lsp::lean_goal::{PLAIN_GOAL, PLAIN_TERM_GOAL};
use gpui::{Entity, Focusable as _, TestAppContext};
use kiln_shell::DockView as _;
use lsp_types::PositionEncodingKind;
use serde_json::{Value, json};

use super::{LeanGoalsPanel, SETTLE, Shown, WATCH};
use crate::{DockPanel, tests::lsp::Lsp};

/// Two lines: the caret's line is the first's `n`, or the second's `rfl`.
const MAIN: &str = "theorem t : ∀ n : ℕ, n = n := by\n  intro n\n  rfl\n";

fn script() -> Script {
    Script {
        initialize: InitializeReply::Result(Box::new(initialize_result(Some(
            PositionEncodingKind::UTF16,
        )))),
        ..Script::default()
    }
}

fn goals(goals: &[&str]) -> Reply {
    Reply::Result(json!({ "rendered": goals.join("\n"), "goals": goals }))
}

fn reply(s: &Lsp, method: &str, reply: Reply) {
    s.fake.set_reply(method, Scripted::now(reply));
}

/// `T.lean` open, synced and focused, with its caret at 0.
fn setup(cx: &mut TestAppContext) -> Lsp {
    let mut s = Lsp::with_fake_clock(cx, script(), Script::default());
    s.set_trust(true);
    std::fs::write(s.path("T.lean"), MAIN).unwrap();
    s.open("T.lean");
    let uri = s.uri("T.lean");
    s.fake
        .wait_for_document(&uri, "didOpen", |r| r.is_some_and(|r| r.open));
    let editor = editor(&s);
    s.cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    s.draw();
    s
}

fn editor(s: &Lsp) -> Entity<EditorView> {
    (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("an editor is shown")
}

fn panel(s: &Lsp) -> Entity<LeanGoalsPanel> {
    (s.workbench).read_with(&s.cx, |w, cx| {
        (w.dock().read(cx).lean_goals().cloned()).expect("the panel was made")
    })
}

fn shown(s: &Lsp) -> Shown {
    panel(s).read_with(&s.cx, |panel, _| panel.shown().clone())
}

/// What the panel would copy: its header, then its blocks.
fn text(s: &Lsp) -> String {
    panel(s).read_with(&s.cx, |panel, _| panel.text())
}

/// The positions the `method` requests were at.
fn asked(s: &Lsp, method: &str) -> Vec<Value> {
    (s.fake.records().into_iter())
        .filter_map(|record| match record {
            Record::Request {
                method: m, params, ..
            } if m == method => Some(params["position"].clone()),
            _ => None,
        })
        .collect()
}

fn position(line: u32, character: u32) -> Value {
    json!({ "line": line, "character": character })
}

/// Lets the caret settle, then draws until the panel shows `want`.
fn settle_until(s: &mut Lsp, want: Shown) {
    s.cx.executor().advance_clock(SETTLE);
    s.until(&format!("the panel to show {want:?}"), |s| {
        shown(s) == want && !panel(s).read_with(&s.cx, |p, _| p.is_waiting())
    });
}

/// Puts the caret at `offset` of the active editor.
fn caret(s: &mut Lsp, offset: usize) {
    editor(s).update(&mut s.cx, |editor, cx| {
        editor.model_mut().set_cursor(offset);
        cx.notify();
    });
    s.draw();
}

/// Turns the Lean server on or off, as a change to the user's settings does.
fn enable_lean(s: &mut Lsp, enabled: bool) {
    s.write_user_settings(&format!("[lsp.servers.lean]\nenabled = {enabled}\n"));
    let mut settings = Settings::default();
    settings.lsp.servers.insert(
        "lean".to_owned(),
        LspServerSettings {
            enabled,
            ..LspServerSettings::default()
        },
    );
    let event = SettingsEvent {
        settings: Arc::new(settings),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    let workbench = s.workbench.clone();
    workbench.update(&mut s.cx, |w, cx| w.reload_settings(&event, cx));
}

/// Lets the panel look again and settle, until it shows `want`.
fn watch_until(s: &mut Lsp, want: Shown) {
    s.until(&format!("the panel to show {want:?} unprompted"), |s| {
        s.cx.executor().advance_clock(WATCH);
        s.cx.executor().advance_clock(SETTLE);
        s.cx.run_until_parked();
        shown(s) == want && !panel(s).read_with(&s.cx, |p, _| p.is_waiting())
    });
}

/// How many `method` requests the fake has answered.
fn replied(s: &Lsp, method: &str) -> usize {
    (s.fake.records().iter())
        .filter(|record| matches!(record, Record::Replied { method: m, .. } if m == method))
        .count()
}

fn show(s: &mut Lsp) {
    s.run("lean.show_goals");
    let (visible, active) = (s.workbench).read_with(&s.cx, |w, cx| {
        let dock = w.dock().read(cx);
        (dock.is_visible(), dock.active())
    });
    assert_eq!((visible, active), (true, DockPanel::LeanGoals));
}

#[gpui::test]
fn shows_the_goals_at_the_caret_and_follows_it(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let two = ["n : ℕ\n⊢ n = n", "⊢ True"];
    reply(&s, PLAIN_GOAL, goals(&two));
    // After `∀ n : ℕ, `: 20 bytes, 16 UTF-16 units.
    let after = MAIN.find("n = n").unwrap();
    caret(&mut s, after);
    show(&mut s);
    // The caret stays in the editor.
    let view = editor(&s);
    let focused =
        s.cx.update(|window, cx| view.focus_handle(cx).is_focused(window));
    assert!(focused);
    settle_until(&mut s, Shown::Goals(two.map(str::to_owned).to_vec()));
    assert_eq!(text(&s), format!("2 goals\n\n{}\n\n{}", two[0], two[1]));
    assert_eq!(asked(&s, PLAIN_GOAL), [position(0, 21)]);

    // The caret moves: asked again there, and its reply shown.
    reply(&s, PLAIN_GOAL, goals(&["⊢ n = n"]));
    let rfl = MAIN.find("rfl").unwrap();
    caret(&mut s, rfl);
    settle_until(&mut s, Shown::Goals(vec!["⊢ n = n".to_owned()]));
    assert_eq!(text(&s), "1 goal\n\n⊢ n = n");
    assert_eq!(asked(&s, PLAIN_GOAL), [position(0, 21), position(2, 2)]);

    // An edit asks again; every goal done.
    reply(&s, PLAIN_GOAL, goals(&[]));
    editor(&s).update(&mut s.cx, |editor, cx| {
        editor.model_mut().insert(" ");
        cx.notify();
    });
    s.draw();
    settle_until(&mut s, Shown::Goals(Vec::new()));
    assert_eq!(text(&s), "No goals");
    assert_eq!(asked(&s, PLAIN_GOAL).len(), 3);
}

#[gpui::test]
fn a_late_reply_to_an_older_ask_is_dropped(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    // The first ask's reply is held on the fake's clock.
    s.fake.set_reply(
        PLAIN_GOAL,
        Scripted {
            reply: goals(&["⊢ first"]),
            delay: Duration::from_secs(5),
        },
    );
    show(&mut s);
    s.cx.executor().advance_clock(SETTLE);
    s.until("the first ask", |s| asked(s, PLAIN_GOAL).len() == 1);
    assert!(panel(&s).read_with(&s.cx, |p, _| p.is_waiting()));

    // The second, at another offset, is answered at once.
    reply(&s, PLAIN_GOAL, goals(&["⊢ second"]));
    caret(&mut s, MAIN.find("rfl").unwrap());
    settle_until(&mut s, Shown::Goals(vec!["⊢ second".to_owned()]));
    assert_eq!(asked(&s, PLAIN_GOAL).len(), 2);

    // Then the first's is released: it doesn't replace the second's.
    s.clock.wait_for_sleep(Duration::from_secs(5));
    s.clock.advance(Duration::from_secs(5));
    s.until("the first reply to be sent", |s| {
        (s.fake.records().iter())
            .filter(
                |record| matches!(record, Record::Replied { method, .. } if method == PLAIN_GOAL),
            )
            .count()
            == 2
    });
    s.draw();
    assert_eq!(shown(&s), Shown::Goals(vec!["⊢ second".to_owned()]));
}

#[gpui::test]
fn term_goal_none_and_no_server_states(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    // No tactic proof there: the term's expected type.
    let range = json!({ "start": position(0, 18), "end": position(0, 19) });
    reply(&s, PLAIN_GOAL, Reply::Result(Value::Null));
    reply(
        &s,
        PLAIN_TERM_GOAL,
        Reply::Result(json!({ "goal": "Type", "range": range })),
    );
    show(&mut s);
    settle_until(&mut s, Shown::Term("Type".to_owned()));
    assert_eq!(text(&s), "Expected type\n\nType");

    // Neither.
    reply(&s, PLAIN_TERM_GOAL, Reply::Result(Value::Null));
    caret(&mut s, 3);
    settle_until(&mut s, Shown::NoGoal);
    assert_eq!(text(&s), "No goal at the cursor");

    // A file that isn't Lean's: no ask.
    let before = asked(&s, PLAIN_GOAL).len();
    s.open("src/main.rs");
    settle_until(&mut s, Shown::NotLean);
    assert_eq!(text(&s), "Open a Lean file to see its goals");
    assert_eq!(asked(&s, PLAIN_GOAL).len(), before);

    // Back on the Lean file, with its server turned off.
    enable_lean(&mut s, false);
    s.open("T.lean");
    settle_until(&mut s, Shown::NoServer);
    assert_eq!(text(&s), "No Lean server is running for this file");
}

#[gpui::test]
fn hidden_panel_asks_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    reply(&s, PLAIN_GOAL, goals(&["⊢ True"]));
    show(&mut s);
    settle_until(&mut s, Shown::Goals(vec!["⊢ True".to_owned()]));
    assert_eq!(asked(&s, PLAIN_GOAL).len(), 1);

    s.run("dock.toggle");
    assert!(!(s.workbench).read_with(&s.cx, |w, cx| w.dock().read(cx).is_visible()));
    // Caret moves and edits, each given time to settle: nothing is asked.
    for offset in [3, 10, MAIN.find("rfl").unwrap()] {
        caret(&mut s, offset);
        s.cx.executor().advance_clock(SETTLE * 2);
        s.draw();
    }
    editor(&s).update(&mut s.cx, |editor, cx| {
        editor.model_mut().insert(" ");
        cx.notify();
    });
    s.draw();
    s.cx.executor().advance_clock(SETTLE * 2);
    s.draw();
    assert_eq!(asked(&s, PLAIN_GOAL).len(), 1);

    // Shown again, it asks once.
    show(&mut s);
    s.cx.executor().advance_clock(SETTLE * 2);
    s.until("the ask", |s| asked(s, PLAIN_GOAL).len() == 2);
    s.cx.executor().advance_clock(SETTLE * 2);
    s.draw();
    assert_eq!(asked(&s, PLAIN_GOAL).len(), 2);
}

/// Changes to the followed state that draw no frame.
#[derive(Clone, Copy, Debug)]
enum Unseen {
    Caret,
    Edit,
    Hide,
}

/// Makes `change` without notifying anything, so no frame follows it.
fn unseen(s: &mut Lsp, change: Unseen) {
    match change {
        Unseen::Caret => editor(s).update(&mut s.cx, |editor, _| {
            editor.model_mut().set_cursor(3);
        }),
        Unseen::Edit => editor(s).update(&mut s.cx, |editor, _| {
            editor.model_mut().insert(" ");
        }),
        Unseen::Hide => {
            let dock = (s.workbench).read_with(&s.cx, |w, _| w.dock().clone());
            dock.update(&mut s.cx, |dock, _| dock.dock_mut().set_visible(false));
        }
    }
}

#[gpui::test]
fn a_change_before_the_next_frame_stops_the_ask_being_sent(cx: &mut TestAppContext) {
    for change in [Unseen::Caret, Unseen::Edit, Unseen::Hide] {
        let mut s = setup(cx);
        reply(&s, PLAIN_GOAL, goals(&["⊢ True"]));
        show(&mut s);
        unseen(&mut s, change);
        s.cx.executor().advance_clock(SETTLE);
        s.cx.run_until_parked();
        // The old ask sent nothing; a newer one, if any, is still settling.
        assert_eq!(asked(&s, PLAIN_GOAL), Vec::<Value>::new(), "{change:?}");
    }
}

#[gpui::test]
fn a_reply_that_lands_before_the_next_frame_is_checked(cx: &mut TestAppContext) {
    for change in [Unseen::Caret, Unseen::Edit, Unseen::Hide] {
        let mut s = setup(cx);
        s.fake.set_reply(
            PLAIN_GOAL,
            Scripted {
                reply: goals(&["⊢ stale"]),
                delay: Duration::from_secs(5),
            },
        );
        show(&mut s);
        s.cx.executor().advance_clock(SETTLE);
        s.until("the ask", |s| asked(s, PLAIN_GOAL).len() == 1);
        s.clock.wait_for_sleep(Duration::from_secs(5));

        unseen(&mut s, change);
        s.clock.advance(Duration::from_secs(5));
        // Not `until`, which draws: only the reply may bring the change in.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while replied(&s, PLAIN_GOAL) == 0 {
            assert!(std::time::Instant::now() < deadline, "no reply: {change:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..20 {
            s.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(shown(&s), Shown::NotLean, "{change:?}");
    }
}

#[gpui::test]
fn follows_the_server_as_it_is_turned_off_on_and_restarted(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    reply(&s, PLAIN_GOAL, goals(&["⊢ first"]));
    show(&mut s);
    settle_until(&mut s, Shown::Goals(vec!["⊢ first".to_owned()]));

    // The caret stays still and the buffer stays shown throughout.
    enable_lean(&mut s, false);
    watch_until(&mut s, Shown::NoServer);

    reply(&s, PLAIN_GOAL, goals(&["⊢ enabled"]));
    enable_lean(&mut s, true);
    watch_until(&mut s, Shown::Goals(vec!["⊢ enabled".to_owned()]));

    reply(&s, PLAIN_GOAL, goals(&["⊢ restarted"]));
    s.run("lsp.restart");
    watch_until(&mut s, Shown::Goals(vec!["⊢ restarted".to_owned()]));
}
