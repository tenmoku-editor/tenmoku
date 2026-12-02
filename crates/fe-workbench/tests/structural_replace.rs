//! Structural replace in a workbench window, through the crate's public
//! API: the replace field shown by its command and a template typed into
//! it, then Replace All, in a file open in an editor and in one that isn't;
//! and a template that doesn't compile, which replaces nothing.

use std::{fs, time::Duration};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorSettings, EditorTheme, commands::RunCommand};
use fe_workbench::{Launch, SearchPanel, Workbench};
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};

/// Longer than the pattern's debounce.
const PAST_DEBOUNCE: Duration = Duration::from_millis(200);

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(PAST_DEBOUNCE);
    draw(cx);
}

/// Types `text` in place of the pattern, then waits out the debounce.
fn type_pattern(search: &Entity<SearchPanel>, text: &str, cx: &mut VisualTestContext) {
    let pattern = search.read_with(cx, |search, _| search.structural_pattern().cloned());
    pattern.expect("Structural is on").update(cx, |view, cx| {
        let model = view.model_mut();
        model.select_all();
        model.insert(text);
        cx.notify();
    });
    settle(cx);
}

fn status(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Option<String> {
    search.read_with(cx, |search, _| {
        search.status().map(|(text, _)| text.to_string())
    })
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::none());
    draw(cx);
}

#[gpui::test]
fn a_structural_replace_swaps_arguments_in_open_and_closed_files(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let a = "fn a() { foo(1, 2); }\n";
    fs::write(root.join("a.rs"), a).unwrap();
    fs::write(root.join("b.rs"), "fn b() { foo(x, y) }\n").unwrap();
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
    });
    let launch = Launch {
        root: Some(root.clone()),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    let run = |id: &str, cx: &mut VisualTestContext| {
        let stack = ContextStack::new()
            .with(ContextFrame::new("workbench"))
            .with(ContextFrame::new("search_panel"));
        let run = RunCommand(Invocation::of(id).unwrap().context(stack));
        cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
        draw(cx);
    };
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = root.join("a.rs");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    run("search.show", cx);
    let search = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).search().clone()
    });

    search.update(cx, |search, cx| search.set_structural(true, cx));
    draw(cx);
    type_pattern(&search, "foo($A, 2)", cx);
    assert_eq!(status(&search, cx).as_deref(), Some("1 result in 1 file"));

    cx.update(|window, cx| window.focus(&search.focus_handle(cx), cx));
    run("search.toggle_replace", cx);
    cx.simulate_input("bar($B, $A)");
    settle(cx);
    assert!(cx.debug_bounds("search-rewrite-error").is_some());
    click("search-replace-all", cx);
    assert!(!cx.has_pending_prompt(), "the pattern has no $B");

    type_pattern(&search, "foo($A, $B)", cx);
    assert_eq!(status(&search, cx).as_deref(), Some("2 results in 2 files"));
    assert!(cx.debug_bounds("search-rewrite-error").is_none());
    assert!(cx.debug_bounds("search-rewrite-text:2").is_some());
    click("search-replace-all", cx);
    let (question, _) = cx.pending_prompt().unwrap();
    assert_eq!(
        question,
        "Replace 2 occurrences across 2 files with “bar($B, $A)”?"
    );
    cx.simulate_prompt_answer("Replace");
    draw(cx);
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced 2 occurrences in 2 files")
    );
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    let text = |cx: &mut VisualTestContext| {
        let editor = editor.as_ref().expect("a.rs is open");
        editor.read_with(cx, |editor, _| editor.model().text().to_string())
    };
    assert_eq!(text(cx), "fn a() { bar(2, 1); }\n");
    assert_eq!(fs::read_to_string(root.join("a.rs")).unwrap(), a);
    assert_eq!(
        fs::read_to_string(root.join("b.rs")).unwrap(),
        "fn b() { bar(y, x) }\n"
    );
}
