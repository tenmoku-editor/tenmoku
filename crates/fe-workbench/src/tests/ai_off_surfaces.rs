//! With the AI features off (`[experimental] ai`, [`crate::ai_features`]),
//! the rest of the AI goes too, after the Chat and Agents panels
//! ([`super::ai_off_window`]): the palette lists none of its commands in
//! the editor, the Problems panel or the terminal; the editor menu has no
//! Ask item, the Problems detail and the Runs view no ask buttons, a failed
//! terminal block no send control and the commit box no Draft from diff; a
//! key for New Agent Terminal, Inline Edit or Draft from diff says the AI
//! is off; and the Settings tab has no `[chat]` or `[agents]`. The AI
//! Changes panel's accept and reject, which LSP previews use, and Ask the
//! Codebase (local search) stay. With the AI features on, all is as it was.

use fe_buffer::Buffer;
use fe_editor::diagnostics::{Diagnostic, Severity};
use fe_runlog::TestId;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln_l10n::tr;

use super::{
    committed_repo,
    editor_menu::{right_click, titles},
    open_trusted,
    remote_no_ai::palette_ids,
    run_command, run_command_in, toasts,
};
use crate::{
    Launch, Workbench,
    dock::problems_panel::{ASK_SELECTOR, DETAIL_SELECTOR, EXPLAIN_SELECTOR},
    open::ConfigDirOverride,
    settings_editor::{Row, SettingsEditor},
    test_run_view::{ACTIONS_SELECTOR, ASK_AGENT_SELECTOR},
    test_runner::{TestOutcome, TestResult, Tracks, set_history_dir},
};

const A: &str = "fn a() {}\n";

/// The AI's commands the palette lists with the editor focused, AI on.
const EDITOR_AI: [&str; 11] = [
    "ai.inline_edit",
    "ai.show_changes",
    "chat.review_latest_changes",
    "ai.changes_revert",
    "agent.new_terminal",
    "agent.review_lane",
    "agent.update_lane",
    "agent.show_audit_log",
    "agent.diff_lane_file",
    "git.draft_commit_message",
    "runs.ask_agent_about_failure",
];

/// The AI's commands the palette lists with the Problems panel focused,
/// AI on.
const PROBLEMS_AI: [&str; 2] = ["problems.ask_agent", "problems.explain"];

/// The AI's command the palette lists with the terminal focused, AI on.
const TERMINAL_AI: [&str; 1] = ["terminal.send_block_to_agent"];

/// Commands the palette lists either way: LSP previews' and local search's.
const KEPT: [&str; 2] = ["ai.changes_accept_all", "search.ask_codebase"];

/// A trusted repository holding `a.rs`, opened with the AI features on if
/// `ai`, in an active window, `a.rs` shown and its editor focused; no
/// language server starts.
fn window(
    cx: &mut TestAppContext,
    ai: bool,
) -> (Entity<Workbench>, &mut VisualTestContext, tempfile::TempDir) {
    cx.executor().allow_parking();
    cx.update(|cx| crate::set_ai_features(cx, ai));
    let dir = committed_repo(&[("a.rs", A)]);
    let launch = Launch {
        root: Some(dir.path().to_owned()),
        file: Some((dir.path().join("a.rs"), Some(Buffer::new(A).into()))),
    };
    let (workbench, cx, _) = open_trusted(cx, launch);
    cx.update(|window, cx| {
        window.activate_window();
        let editor = workbench.read(cx).active_editor(cx).cloned().unwrap();
        window.focus(&editor.focus_handle(cx), cx);
    });
    draw(cx);
    (workbench, cx, dir)
}

fn draw(cx: &mut VisualTestContext) {
    super::draw(cx);
    super::draw(cx);
}

/// Whether the focused element's key contexts have `name`.
fn focused_in(name: &str, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| {
        (window.context_stack().iter())
            .any(|context| (context.primary()).is_some_and(|entry| entry.key.as_ref() == name))
    })
}

/// The palette's ids opened where focus is, in `name`'s key context; then
/// it's closed.
fn palette_in(
    workbench: &Entity<Workbench>,
    name: &str,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    assert!(focused_in(name, cx), "{name} has focus");
    let ids = palette_ids(workbench, cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    ids
}

/// Of `ids`, those `listed` has.
fn listed<'a>(ids: &[&'a str], shown: &[String]) -> Vec<&'a str> {
    (ids.iter().copied())
        .filter(|id| shown.iter().any(|shown| shown == id))
        .collect()
}

/// Whether `selector` was drawn.
fn drawn(selector: &str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector.to_owned().leak()).is_some()
}

/// Shows an error on `a.rs` in the Problems panel, selected, its detail
/// drawn, the panel focused.
fn problem(workbench: &Entity<Workbench>, dir: &tempfile::TempDir, cx: &mut VisualTestContext) {
    let diagnostic = Diagnostic {
        source: Some("rustc".into()),
        ..Diagnostic::new(Severity::Error, "cannot find `a`")
    };
    let path = dir.path().join("a.rs");
    workbench.update(cx, |workbench, cx| {
        workbench.set_diagnostics_for_audit(&path, vec![(3..4, diagnostic)], cx)
    });
    run_command("problems.show", cx);
    cx.simulate_keystrokes("down");
    draw(cx);
    assert!(drawn(DETAIL_SELECTOR, cx), "the detail is drawn");
}

/// Shows a failed test, selected, in the Runs tool window, its actions
/// drawn; its history kept in `state`.
fn failed_test(
    workbench: &Entity<Workbench>,
    state: &tempfile::TempDir,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, cx| set_history_dir(cx, state.path().to_owned()));
    run_command("runs.show", cx);
    let result = TestResult {
        id: TestId::new("p", "tests::adds"),
        outcome: TestOutcome::Failed,
        output: "assertion failed\n".to_owned(),
        secs: Some(0.01),
    };
    workbench.update(cx, |workbench, cx| {
        workbench.record_test_run("cargo test", vec![result], Tracks::default(), cx)
    });
    draw(cx);
    let panel = workbench.read_with(cx, |workbench, _| workbench.runs_panel().clone());
    panel.update(cx, |panel, cx| {
        panel.list().update(cx, |list, cx| list.select(0, cx))
    });
    draw(cx);
    let view = panel.read_with(cx, |panel, _| panel.detail().clone());
    let tree = view.read_with(cx, |view, _| view.tree().clone());
    let at = tree.read_with(cx, |tree, _| {
        (tree.delegate().rows().iter()).position(|row| row.label == "adds")
    });
    tree.update(cx, |tree, cx| tree.select(at.expect("a row"), cx));
    draw(cx);
    assert!(
        drawn(ACTIONS_SELECTOR, cx),
        "the failure's actions are drawn"
    );
}

/// Opens a terminal session whose `false` failed, shown and focused: the
/// failed block's send control's selector. The session is a /bin/sh
/// script.
fn failed_block(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";
    let bytes =
        format!("{PROMPT}false\r\n\x1b]133;C\x07oops\r\n\x1b]133;D;1\x07\x1b]133;A\x07ready $ ");
    super::terminal_session(workbench, &bytes, "ready", cx);
    let panel = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    let failed = panel.read_with(cx, |panel, cx| panel.failed_blocks(cx).1);
    assert_eq!(failed.len(), 1, "the block failed");
    format!("terminal-send-block-{}", failed[0].id)
}

/// The editor menu's last group, opened by a right-click on `a.rs`, with
/// its first `selected` characters selected; then it's closed.
fn editor_menu_last(
    workbench: &Entity<Workbench>,
    selected: usize,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    let editor = editor.expect("a.rs is shown");
    editor.update(cx, |view, cx| {
        view.model_mut().select_range(0..selected, false);
        cx.notify();
    });
    draw(cx);
    right_click(&editor, selected / 2, cx);
    let last = titles(&editor, cx).pop().unwrap_or_default();
    cx.simulate_keystrokes("escape");
    draw(cx);
    last
}

/// Draft from diff's button as the Changes panel's commit box next draws
/// it, which must be drawn: whether it's there.
fn draft_button(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    run_command("git.show_changes", cx);
    let panel = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).changes().clone()
    });
    assert!(
        panel.read_with(cx, |panel, _| panel.commit_box().is_some()),
        "the commit box is drawn"
    );
    panel.read_with(cx, |panel, _| panel.take_drawn_draft());
    draw(cx);
    let draft = panel
        .read_with(cx, |panel, _| panel.take_drawn_draft())
        .is_some();
    assert_eq!(draft, drawn("commit-draft", cx));
    draft
}

/// The Settings tab's rows, opened over an empty config directory in
/// `config`, with `query` searched for: `# Title` for a group's heading,
/// a setting's dotted key.
fn settings_rows(
    workbench: &Entity<Workbench>,
    config: &tempfile::TempDir,
    query: &str,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.update(|_, cx| cx.set_global(ConfigDirOverride(Some(config.path().to_owned()))));
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.open_settings_ui(window, cx)
    });
    draw(cx);
    let editor = workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        let tab = &pane.tabs()[pane.active().unwrap()];
        tab.item().downcast::<SettingsEditor>().unwrap()
    });
    let search = editor.read_with(cx, |editor, _| editor.search_input().clone());
    search.update(cx, |search, cx| search.clear(cx));
    cx.update(|window, cx| window.focus(&search.focus_handle(cx), cx));
    if !query.is_empty() {
        cx.simulate_input(query);
    }
    draw(cx);
    editor.read_with(cx, |editor, _| {
        let model = editor.model().expect("the settings are read");
        (editor.rows().iter())
            .map(|row| match row {
                Row::Group(title) => format!("# {title}"),
                Row::Setting(ix) => model.entries()[*ix].key_path(),
            })
            .collect()
    })
}

/// The titles of the Settings tab's groups under `chat` and `agents`.
fn ai_group_titles(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let editor = workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        let tab = &pane.tabs()[pane.active().unwrap()];
        tab.item().downcast::<SettingsEditor>().unwrap()
    });
    editor.read_with(cx, |editor, _| {
        (editor.model().unwrap().groups().iter())
            .filter(|group| {
                matches!(
                    group.key.first().map(String::as_str),
                    Some("chat" | "agents")
                )
            })
            .map(|group| format!("# {}", group.title))
            .collect()
    })
}

/// Of `rows`, the AI's: its settings and its groups' headings.
fn ai_rows(rows: &[String], titles: &[String]) -> Vec<String> {
    (rows.iter())
        .filter(|row| {
            row.starts_with("chat.") || row.starts_with("agents.") || titles.contains(row)
        })
        .cloned()
        .collect()
}

#[gpui::test]
fn an_ai_off_palette_lists_no_ai_command(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = window(cx, false);
    let all = [&EDITOR_AI[..], &PROBLEMS_AI, &TERMINAL_AI].concat();
    let ids = palette_in(&workbench, "editor", cx);
    assert_eq!(
        listed(&all, &ids),
        Vec::<&str>::new(),
        "with the editor focused"
    );
    assert_eq!(listed(&KEPT, &ids), KEPT, "with the editor focused");

    problem(&workbench, &dir, cx);
    let ids = palette_in(&workbench, "problems_panel", cx);
    assert_eq!(
        listed(&all, &ids),
        Vec::<&str>::new(),
        "with Problems focused"
    );
    assert_eq!(listed(&KEPT, &ids), KEPT, "with Problems focused");

    // The session is a /bin/sh script.
    #[cfg(not(windows))]
    {
        failed_block(&workbench, cx);
        let ids = palette_in(&workbench, "terminal", cx);
        assert_eq!(
            listed(&all, &ids),
            Vec::<&str>::new(),
            "with the terminal focused"
        );
        assert!(ids.iter().any(|id| id == "terminal.new"), "{ids:?}");
    }
}

#[gpui::test]
fn an_ai_off_editor_menu_has_no_ask_item(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = window(cx, false);
    for selected in [0, 2] {
        let last = editor_menu_last(&workbench, selected, cx);
        assert!(
            !last.iter().any(|title| title.starts_with("Ask Agent")),
            "selected {selected}: {last:?}"
        );
    }
}

#[gpui::test]
fn ai_off_problems_and_runs_have_no_ask_buttons(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = window(cx, false);
    problem(&workbench, &dir, cx);
    assert!(!drawn(ASK_SELECTOR, cx));
    assert!(!drawn(EXPLAIN_SELECTOR, cx));
    let state = tempfile::tempdir().unwrap();
    failed_test(&workbench, &state, cx);
    assert!(!drawn(ASK_AGENT_SELECTOR, cx));
}

#[gpui::test]
#[cfg_attr(windows, ignore = "runs a /bin/sh script in the terminal")]
fn an_ai_off_terminal_draws_no_send_control_on_a_failed_block(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = window(cx, false);
    let control = failed_block(&workbench, cx);
    assert!(!drawn(&control, cx));
}

#[gpui::test]
fn an_ai_off_commit_box_has_no_draft_button(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = window(cx, false);
    assert!(!draft_button(&workbench, cx));
}

#[gpui::test]
fn ai_off_key_runs_say_ai_is_off(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = window(cx, false);
    let notice = tr!("workbench-dock-ai-off").to_string();
    let lanes = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| workbench.lanes.read(cx).lanes().len())
    };
    let before = lanes(cx);
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    let editor = editor.unwrap().entity_id();
    for (id, frames) in [
        ("agent.new_terminal", &["workbench"][..]),
        ("ai.inline_edit", &["workbench", "editor"]),
        ("git.draft_commit_message", &["workbench"]),
    ] {
        run_command_in(id, frames, cx);
        assert_eq!(
            toasts(&workbench, cx),
            std::slice::from_ref(&notice),
            "{id}"
        );
        let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
        layer.update(cx, |layer, cx| layer.dismiss_all(cx));
        draw(cx);
    }
    assert_eq!(lanes(cx), before, "no lane opened");
    let input = cx.update(|_, cx| crate::inline_edit::open_for(editor, cx));
    assert!(input.is_none(), "no inline edit input");
    let changes = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).changes().clone()
    });
    assert!(
        !changes.read_with(cx, |changes, _| changes.drafting()),
        "no draft"
    );
}

#[gpui::test]
fn the_ai_off_settings_tab_has_no_chat_or_agents_section(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = window(cx, false);
    let config = tempfile::tempdir().unwrap();
    let rows = settings_rows(&workbench, &config, "", cx);
    let titles = ai_group_titles(&workbench, cx);
    assert!(!titles.is_empty(), "the schema has chat and agents groups");
    assert_eq!(ai_rows(&rows, &titles), Vec::<String>::new());
    assert!(rows.iter().any(|row| row == "experimental.ai"), "{rows:?}");
    for query in ["chat", "agents", "model"] {
        let rows = settings_rows(&workbench, &config, query, cx);
        assert_eq!(ai_rows(&rows, &titles), Vec::<String>::new(), "{query}");
    }
}

#[gpui::test]
fn an_ai_on_window_still_offers_them(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = window(cx, true);
    let ids = palette_in(&workbench, "editor", cx);
    assert_eq!(
        listed(&EDITOR_AI, &ids),
        EDITOR_AI,
        "with the editor focused"
    );
    for selected in [0, 2] {
        let last = editor_menu_last(&workbench, selected, cx);
        assert!(
            last.iter().any(|title| title.starts_with("Ask Agent")),
            "selected {selected}: {last:?}"
        );
    }

    problem(&workbench, &dir, cx);
    assert!(drawn(ASK_SELECTOR, cx) && drawn(EXPLAIN_SELECTOR, cx));
    let ids = palette_in(&workbench, "problems_panel", cx);
    assert_eq!(
        listed(&PROBLEMS_AI, &ids),
        PROBLEMS_AI,
        "with Problems focused"
    );

    let state = tempfile::tempdir().unwrap();
    failed_test(&workbench, &state, cx);
    assert!(drawn(ASK_AGENT_SELECTOR, cx));

    #[cfg(not(windows))]
    {
        let control = failed_block(&workbench, cx);
        assert!(drawn(&control, cx));
        let ids = palette_in(&workbench, "terminal", cx);
        assert_eq!(
            listed(&TERMINAL_AI, &ids),
            TERMINAL_AI,
            "with the terminal focused"
        );
    }

    assert!(draft_button(&workbench, cx));

    let config = tempfile::tempdir().unwrap();
    let rows = settings_rows(&workbench, &config, "", cx);
    let titles = ai_group_titles(&workbench, cx);
    let ai = ai_rows(&rows, &titles);
    assert!(ai.iter().any(|row| row.starts_with("chat.")), "{rows:?}");
    assert!(ai.iter().any(|row| row.starts_with("agents.")), "{rows:?}");
}
