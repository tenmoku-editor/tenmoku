//! Key bindings dispatch through the command registries: one keymap file
//! binds them all, keystrokes become recorded invocations, and the recordings
//! replay headlessly.

use std::{cell::RefCell, rc::Rc};

use fe_buffer::Buffer;
use fe_command::{ContextStack, Invocation, Source, Value};
use fe_editor::{
    EditorModel, Movement,
    commands::{EditorTarget, HeadlessHost},
};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{
    commands::{RunCommand, observe_invocations},
    *,
};

/// A focused editor showing `text` with the caret at its end, and every
/// invocation the registries dispatch from then on.
fn recording_editor<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (
    Entity<EditorView>,
    &'a mut VisualTestContext,
    Rc<RefCell<Vec<Invocation>>>,
) {
    cx.update(init);
    let recorded = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let recorded = recorded.clone();
        observe_invocations(cx, move |invocation| {
            recorded.borrow_mut().push(invocation.clone())
        });
    });
    let text = text.to_string();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut model = EditorModel::new(Buffer::new(&text), None);
        model.set_cursor(text.len());
        EditorView::new(model, EditorTheme::default_dark(cx), cx)
    });
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    cx.run_until_parked();
    (view, cx, recorded)
}

fn text_and_selections(model: &EditorModel) -> (String, Vec<fe_buffer::ResolvedSelection>) {
    (model.text().to_string(), model.selections())
}

#[gpui::test]
fn table_is_the_only_binding_source(cx: &mut TestAppContext) {
    // The table is now `fe_keymap::DEFAULT_MACOS`; `keymap_tests` checks
    // its rows. GPUI's own keymap stays empty.
    let keymap = default_keymap();
    let bindings = keymap.bindings();
    crate::keymap_tests::assert_no_duplicates(bindings);
    let editor = fe_editor::commands::context();
    let workbench = |binding: &fe_keymap::Binding| {
        let context = binding.context.as_ref().map(ToString::to_string);
        crate::keymap_tests::is_window_key(binding)
            || matches!(
                context.as_deref(),
                Some(
                    "workbench"
                        | "workbench && !terminal"
                        | "workbench && debug_session"
                        | "workbench && debug_running"
                        | "workbench && debug_stopped"
                        | "zen_mode"
                        | "terminal"
                        | "picker"
                        | "picker && clipboard_history"
                        | "picker && clipboard_history && text_input"
                        | "text_input"
                        | "(settings_editor || find_bar || search_panel || shortcuts_editor || inline_edit || vim_line || git_log_panel || debug_panel) && text_input"
                        | "search_panel"
                        | "search_panel && text_input"
                        | "find_bar"
                        | "find_bar && text_input"
                        | "editor || find_bar"
                        | "editor && find_open && !completion && !ghost_text && !peek_shown && !multi_cursor && (!vim.enabled || vim.mode == normal && !vim.pending)"
                        | "vim_line"
                        | "vim_line && text_input"
                        | "inline_edit"
                        | "inline_edit && text_input"
                        | "project_panel"
                        | "ReferencesPanel"
                        | "ReferencesPanel && vim"
                        | "search_results"
                        | "search_results && vim"
                        | "project_panel && vim"
                        | "problems_panel"
                        | "ai_changes"
                        | "problems_panel && vim"
                        | "outline_panel"
                        | "outline_panel && vim"
                        | "find_bar && replace_input && text_input"
                        | "editor && vim.mode == normal && !vim.pending"
                        | "editor && vim.mode == normal && !vim.pending && !vim.replace_with_register"
                        | "editor && vim.visual && !vim.replace_with_register"
                        | "workbench && !terminal && !vim_line && !(editor && vim.enabled)"
                        | "editor && vim.mode == normal"
                        | "editor && vim.mode == insert"
                        | "editor && vim.mode == replace"
                        | "editor && vim.visual"
                        | "completion"
                        | "ghost_text"
                        | "editor && proposal"
                        | "(project_panel || outline_panel || ReferencesPanel || problems_panel || runs_panel || ports_panel || debug_panel || quickfix_panel || search_results || git_panel) && vim && !editor && !text_input"
                        | "(project_panel || outline_panel || ReferencesPanel || problems_panel || runs_panel || ports_panel || debug_panel || quickfix_panel || search_results || git_panel || git_log_panel || terminal_panel) && vim && !editor && !text_input"
                )
            )
    };
    // The editor's own and the workbench's are both there.
    assert!(
        bindings
            .iter()
            .any(|binding| binding.depth(&editor) == Some(1))
    );
    assert!(bindings.iter().any(workbench));
    let others: Vec<_> = bindings
        .iter()
        .filter(|binding| binding.depth(&editor) != Some(1) && !workbench(binding))
        .map(|binding| {
            (
                binding.keys.to_string(),
                binding.command.as_str(),
                binding.context.is_none(),
            )
        })
        .collect();
    let context_free = [
        ("cmd-q", "app.quit"),
        ("cmd-h", "app.hide"),
        ("alt-cmd-h", "app.hide_others"),
        ("cmd-m", "window.minimize"),
        ("ctrl-cmd-f", "window.toggle_fullscreen"),
        ("cmd-shift-w", "window.close"),
    ]
    .map(|(keys, command)| {
        let keys = fe_keymap::KeySequence::parse(keys).unwrap().to_string();
        (keys, command, true)
    });
    // Emmet's Tab (fe-workbench's emmet.rs), in an editor with its flag,
    // which the keymap has before the window keys; then a focused toast's
    // keys (A11Y-16a), then the git keys outside `editor`: the Changes
    // panel's, the diff view's and a commit diff's.
    let context_free: Vec<_> = std::iter::once(("tab".to_string(), "emmet.expand_or_tab", false))
        .chain(context_free)
        .chain([
            ("tab".to_string(), "toast.next_button", false),
            ("shift-tab".to_string(), "toast.previous_button", false),
            ("escape".to_string(), "toast.dismiss", false),
        ])
        .chain([
            ("ctrl-shift-g".to_string(), "git.show_changes", true),
            ("cmd-k g u".to_string(), "git.update_project", true),
            ("cmd-k g f".to_string(), "git.fetch", true),
            ("cmd-k g p".to_string(), "git.push", true),
            ("cmd-k g b".to_string(), "git.create_branch", true),
            ("f7".to_string(), "diff.next_change", false),
            ("shift-f7".to_string(), "diff.previous_change", false),
            ("alt-f5".to_string(), "diff.next_change", false),
            ("alt-shift-f5".to_string(), "diff.previous_change", false),
            // The same in a commit's change to all its files (A11Y-16b).
            ("f7".to_string(), "diff.next_change", false),
            ("shift-f7".to_string(), "diff.previous_change", false),
            ("alt-f5".to_string(), "diff.next_change", false),
            ("alt-shift-f5".to_string(), "diff.previous_change", false),
            ("cmd-enter".to_string(), "git.commit_box.commit", false),
        ])
        // The chat composer's keys.
        .chain([
            ("enter".to_string(), "chat.send", false),
            ("shift-enter".to_string(), "editor.newline", false),
            ("escape".to_string(), "chat.stop", false),
        ])
        // Peek Definition's, in its widget and the excerpt in it.
        .chain([
            ("escape".to_string(), "peek.close", false),
            ("escape".to_string(), "peek.close", false),
            ("enter".to_string(), "peek.open", false),
            ("escape".to_string(), "peek.close", false),
        ])
        // The image viewer's zoom keys.
        .chain([
            ("cmd-=".to_string(), "image.zoom_in", false),
            ("cmd-+".to_string(), "image.zoom_in", false),
            ("cmd--".to_string(), "image.zoom_out", false),
            ("cmd-0".to_string(), "image.zoom_fit", false),
            ("cmd-1".to_string(), "image.zoom_actual", false),
        ])
        // The hex viewer's.
        .chain([
            ("cmd-f".to_string(), "hex.find", false),
            ("ctrl-g".to_string(), "hex.go_to_offset", false),
            ("cmd-c".to_string(), "hex.copy", false),
            ("cmd-g".to_string(), "hex.find_next", false),
            ("cmd-shift-g".to_string(), "hex.find_previous", false),
        ])
        // A notebook's (fe-workbench's notebook.rs), in an editor with its
        // cells.
        .chain([
            (
                "shift-enter".to_string(),
                "notebook.run_cell_and_advance",
                false,
            ),
            ("ctrl-enter".to_string(), "notebook.run_cell", false),
        ])
        // A SQL editor's (fe-workbench's sql_run.rs).
        .chain([("cmd-enter".to_string(), "sql.run", false)])
        .collect();
    assert_eq!(others, context_free);
    for binding in bindings {
        assert_eq!(binding.invocation(&editor).source, Source::Keyboard);
    }

    cx.update(init);
    let gpui_bindings = cx.update(|cx| cx.key_bindings().borrow().bindings().count());
    assert_eq!(gpui_bindings, 0);
}

#[gpui::test]
fn keystrokes_dispatch_through_the_registry(cx: &mut TestAppContext) {
    let (view, cx, recorded) = recording_editor(cx, "ab");
    cx.simulate_keystrokes("x y left cmd-z");

    let insert = |text: &str| {
        Invocation::of("editor.insert")
            .unwrap()
            .args(Value::from_iter([("text", text)]))
    };
    let expected: Vec<Invocation> = [
        insert("x"),
        insert("y"),
        Invocation::of("editor.move_left").unwrap(),
        Invocation::of("editor.undo").unwrap(),
    ]
    .into_iter()
    .map(|invocation| {
        invocation
            .source(Source::Keyboard)
            .context(fe_editor::commands::context())
    })
    .collect();
    assert_eq!(*recorded.borrow(), expected);
    assert_eq!(
        expected[0].context,
        ContextStack::new().with(fe_command::ContextFrame::new("editor"))
    );

    // What the view did before keys went through the registry: the same
    // calls on the model directly.
    let mut before = EditorModel::new(Buffer::new("ab"), None);
    before.set_cursor(2);
    before.insert("x");
    before.insert("y");
    before.move_cursors(Movement::Left, false);
    before.undo().unwrap();
    let shown = view.update(cx, |view, _| text_and_selections(view.model()));
    assert_eq!(shown, text_and_selections(&before));
}

#[gpui::test]
fn recorded_keystrokes_replay_headless(cx: &mut TestAppContext) {
    let start = "one two three";
    let (view, cx, recorded) = recording_editor(cx, start);
    cx.simulate_keystrokes("cmd-left h i space alt-right shift-left cmd-x cmd-v enter cmd-z");
    let shown = view.update(cx, |view, _| text_and_selections(view.model()));
    assert_eq!(shown.0, "hi one two three");

    let json = serde_json::to_string(&*recorded.borrow()).unwrap();
    let replayed: Vec<Invocation> = serde_json::from_str(&json).unwrap();
    assert_eq!(*recorded.borrow(), replayed);
    assert!(
        replayed
            .iter()
            .any(|i| i.command.as_str() == "editor.insert")
    );
    assert_eq!(replayed.len(), 10);

    let registry = fe_editor::commands::registry();
    let mut model = EditorModel::new(Buffer::new(start), None);
    model.set_cursor(start.len());
    let mut host = HeadlessHost::new();
    for invocation in &replayed {
        registry
            .dispatch(&mut EditorTarget::new(&mut model, &mut host), invocation)
            .unwrap();
    }
    assert_eq!(text_and_selections(&model), shown);
}

#[gpui::test]
fn app_commands_propagate_from_the_editor(cx: &mut TestAppContext) {
    let (view, cx, recorded) = recording_editor(cx, "ab");
    cx.simulate_keystrokes("cmd-q");
    let quit = Invocation::of("app.quit")
        .unwrap()
        .source(Source::Keyboard)
        .context(fe_editor::commands::context());
    assert_eq!(*recorded.borrow(), std::slice::from_ref(&quit));

    let unknown = RunCommand(Invocation::of("nowhere.unknown").unwrap());
    cx.update(|window, cx| {
        assert!(view.focus_handle(cx).is_focused(window));
        window.dispatch_action(Box::new(unknown), cx);
    });
    cx.run_until_parked();
    assert_eq!(recorded.borrow().len(), 1);
    assert_eq!(
        view.update(cx, |view, _| view.model().text().to_string()),
        "ab"
    );

    // Unfocused, the app gets it straight from the keymap, in no context.
    cx.update(|window, cx| window.blur(cx));
    cx.simulate_keystrokes("cmd-q");
    assert_eq!(
        *recorded.borrow(),
        [quit.clone(), quit.context(ContextStack::new())]
    );
}
