//! Structural replace (structural_search.rs and search_replace.rs): the
//! rewrites previewed under their matches, Replace All, a file's and a
//! match's, in open files and closed ones, flagged matches left out, files
//! changed since the scan, and a template that doesn't compile; and the
//! scan's limit with a dirty file no glob can name.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorView, commands::RunCommand};
use fe_project::SearchOptions;
use fe_structural::{Pattern, Rewrite};
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};

use super::{
    MakeEdits as _, SearchPanel,
    structural_search::{DEBOUNCE, StructuralReplacer},
};
use crate::{Workbench, dock::DockOp, tests::draw};

const A_RS: &str = "fn a() {\n    foo(1, 2);\n    foo(x, y);\n}\n";
const B_RS: &str = "fn b() { foo(3, 4); }\n";
const C_RS: &str = "fn c() {\n    foo(\n        5,\n        6\n    );\n}\n";
/// The template that swaps `foo`'s two arguments.
const SWAP: &str = "bar($B, $A)";

/// A project of `files`, by path from its root, in a temporary directory.
fn project(files: &[(&str, &[u8])]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for (rel, bytes) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    (dir, root)
}

/// A workbench on `root` with the Search panel shown, searching on one
/// thread so results come in path order, and `pattern` run in it as Rust.
fn searching<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    pattern: &str,
) -> (
    Entity<Workbench>,
    Entity<SearchPanel>,
    &'a mut VisualTestContext,
) {
    let (workbench, cx) = crate::tests::open_root(cx, root);
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_dock_op(DockOp::ShowSearch, window, cx)
        })
    });
    let search = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).search().clone()
    });
    search.update(cx, |search, cx| {
        search.set_options(SearchOptions {
            threads: 1,
            ..SearchOptions::default()
        });
        search.set_structural(true, cx);
    });
    draw(cx);
    type_pattern(&search, pattern, cx);
    (workbench, search, cx)
}

/// Puts `text` in the pattern field as typing it would, and runs it.
fn type_pattern(search: &Entity<SearchPanel>, text: &str, cx: &mut VisualTestContext) {
    let editor = search.read_with(cx, |search, _| search.structural_pattern().cloned());
    editor.unwrap().update(cx, |view, cx| {
        let model = view.model_mut();
        model.select_all();
        model.insert(text);
        cx.notify();
    });
    settle(cx);
}

/// Waits out the debounce, and what the run it starts sends.
fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(DEBOUNCE);
    draw(cx);
}

/// Runs `command` with the panel focused, as its key would.
fn command(id: &str, search: &Entity<SearchPanel>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&search.focus_handle(cx), cx));
    let stack = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("search_panel"))
        .with(ContextFrame::new("search_results"));
    let run = RunCommand(Invocation::of(id).unwrap().context(stack));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Shows the replace field and types `template` in it, in place of what it
/// holds, and waits for the rewrites.
fn template(search: &Entity<SearchPanel>, template: &str, cx: &mut VisualTestContext) {
    if cx.debug_bounds("search-replace-field").is_none() {
        command("search.toggle_replace", search, cx);
    }
    let input = search.read_with(cx, |search, _| search.replace_input().clone());
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    input.update(cx, |input, cx| input.set_text("", cx));
    cx.simulate_input(template);
    settle(cx);
}

fn rewrites(
    search: &Entity<SearchPanel>,
    cx: &mut VisualTestContext,
) -> Vec<(usize, String, bool)> {
    search.read_with(cx, |search, _| search.rewrites_shown())
}

fn status(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Option<String> {
    search.read_with(cx, |search, _| search.status_text())
}

fn error(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Option<String> {
    search.read_with(cx, |search, _| search.rewrite_error_shown())
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::none());
    draw(cx);
}

/// Clicks the button `selector` names on result row `row`.
fn click_row(selector: &str, row: usize, cx: &mut VisualTestContext) {
    let selector: &'static str = format!("{selector}:{row}").leak();
    click(selector, cx);
}

fn prompt(cx: &mut VisualTestContext) -> Option<(String, String)> {
    cx.pending_prompt()
}

/// Replace All, answered Replace; what it asked.
fn replace_all(cx: &mut VisualTestContext) -> String {
    click("search-replace-all", cx);
    let (question, _) = prompt(cx).expect("Replace All asks first");
    cx.simulate_prompt_answer("Replace");
    draw(cx);
    question
}

fn read(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join(name)).unwrap()
}

/// Opens `name` in the active pane.
fn open(
    workbench: &Entity<Workbench>,
    root: &Path,
    name: &str,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = root.join(name);
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the file opened")
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

/// Puts `text` in `editor`, unsaved.
fn edit(editor: &Entity<EditorView>, text: &str, cx: &mut VisualTestContext) {
    editor.update(cx, |view, cx| {
        let model = view.model_mut();
        model.select_all();
        model.insert(text);
        cx.notify();
    });
    draw(cx);
}

/// Undoes in `editor`, as cmd-z does.
fn undo(editor: &Entity<EditorView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_keystrokes("cmd-z");
    draw(cx);
}

/// `a.rs`, `b.rs` and `c.rs`, four matches of `foo($A, $B)`.
fn three() -> (tempfile::TempDir, PathBuf) {
    let files = [("a.rs", A_RS), ("b.rs", B_RS), ("c.rs", C_RS)];
    project(&files.map(|(rel, text)| (rel, text.as_bytes())))
}

#[gpui::test]
fn rewrite_field_shows_the_rewritten_text_under_each_match_as_an_added_row(
    cx: &mut TestAppContext,
) {
    let (_dir, root) = three();
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    assert_eq!(rewrites(&search, cx), [], "the replace field isn't shown");
    template(&search, SWAP, cx);
    let shown = |rewrites: &[(usize, &str)]| -> Vec<(usize, String, bool)> {
        (rewrites.iter())
            .map(|&(row, text)| (row, text.to_owned(), false))
            .collect()
    };
    // Rows: a.rs, its two matches each with its rewrite under it, b.rs, …
    assert_eq!(
        rewrites(&search, cx),
        shown(&[
            (2, "bar(2, 1)"),
            (4, "bar(y, x)"),
            (7, "bar(4, 3)"),
            (10, "bar(6, 5)")
        ])
    );
    assert!(cx.debug_bounds("search-rewrite-text:2").is_some(), "drawn");
    assert_eq!(status(&search, cx).as_deref(), Some("4 results in 3 files"));

    // The rows' keys go past them, and a click on one is its match's.
    command("search.focus_results", &search, cx);
    for (id, selected) in [
        ("search.select_next", 3),
        ("search.select_next", 5),
        ("search.select_previous", 3),
        ("search.select_last", 9),
    ] {
        command(id, &search, cx);
        assert_eq!(search.read_with(cx, |s, _| s.selected()), Some(selected));
    }
    click("search-rewrite-text:4", cx);
    assert_eq!(search.read_with(cx, |s, _| s.selected()), Some(3));

    // As typed, and gone with the field, or with nothing to show.
    template(&search, "baz($A)", cx);
    assert_eq!(rewrites(&search, cx)[0].1, "baz(1)");
    template(&search, "", cx);
    assert_eq!(rewrites(&search, cx), []);
    template(&search, SWAP, cx);
    assert_eq!(rewrites(&search, cx).len(), 4);
    command("search.toggle_replace", &search, cx);
    assert_eq!(rewrites(&search, cx), []);
}

#[gpui::test]
fn a_dirty_buffers_rewrites_are_of_its_text_in_memory(cx: &mut TestAppContext) {
    let (_dir, root) = three();
    let (workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    let editor = open(&workbench, &root, "a.rs", cx);
    edit(&editor, "fn m() { foo(m, n); }\n", cx);
    template(&search, SWAP, cx);
    assert_eq!(rewrites(&search, cx)[0], (2, "bar(n, m)".into(), false));
}

#[gpui::test]
fn replace_all_rewrites_every_match_in_open_and_closed_files_with_counts_first(
    cx: &mut TestAppContext,
) {
    let (_dir, root) = three();
    let (workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    let editor = open(&workbench, &root, "a.rs", cx);
    template(&search, SWAP, cx);

    click("search-replace-all", cx);
    let question = "Replace 4 occurrences across 3 files with “bar($B, $A)”?";
    assert_eq!(prompt(cx).unwrap().0, question, "counts first");
    cx.simulate_prompt_answer("Cancel");
    draw(cx);
    assert_eq!(text(&editor, cx), A_RS);
    assert_eq!(read(&root, "b.rs"), B_RS);

    assert_eq!(replace_all(cx), question);
    let a = "fn a() {\n    bar(2, 1);\n    bar(y, x);\n}\n";
    assert_eq!(text(&editor, cx), a, "open, in its buffer");
    assert_eq!(read(&root, "a.rs"), A_RS, "left unsaved");
    assert_eq!(read(&root, "b.rs"), "fn b() { bar(4, 3); }\n");
    assert_eq!(read(&root, "c.rs"), "fn c() {\n    bar(6, 5);\n}\n");
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced 4 occurrences in 3 files")
    );
}

#[gpui::test]
fn open_files_get_one_undo_step_and_one_undo_restores_the_whole_file(cx: &mut TestAppContext) {
    let (_dir, root) = three();
    let (workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    let editor = open(&workbench, &root, "a.rs", cx);
    let typed = A_RS.replace("foo(x, y)", "foo(p, q)");
    edit(&editor, &typed, cx);
    template(&search, SWAP, cx);
    replace_all(cx);
    let replaced = "fn a() {\n    bar(2, 1);\n    bar(q, p);\n}\n";
    assert_eq!(text(&editor, cx), replaced);
    undo(&editor, cx);
    assert_eq!(text(&editor, cx), typed, "both matches, and nothing more");
}

#[gpui::test]
fn replace_one_match_and_replace_one_file_touch_only_those(cx: &mut TestAppContext) {
    let (_dir, root) = three();
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, SWAP, cx);
    // a.rs's second match.
    click_row("search-replace-match", 3, cx);
    let one = "fn a() {\n    foo(1, 2);\n    bar(y, x);\n}\n";
    assert_eq!(read(&root, "a.rs"), one);
    assert_eq!(
        (read(&root, "b.rs"), read(&root, "c.rs")),
        (B_RS.into(), C_RS.into())
    );
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced 1 occurrence in 1 file")
    );
    // The results are a.rs and its other match, b.rs (row 3), c.rs.
    click_row("search-replace-file", 3, cx);
    assert_eq!(read(&root, "a.rs"), one);
    assert_eq!(read(&root, "b.rs"), "fn b() { bar(4, 3); }\n");
    assert_eq!(read(&root, "c.rs"), C_RS);
}

#[gpui::test]
fn matches_whose_rewrite_would_break_the_syntax_are_flagged_skipped_and_named_in_the_outcome(
    cx: &mut TestAppContext,
) {
    let a = "fn a() {\n    foo(1, 2);\n    foo(\"s\", 2);\n}\n";
    let b = "fn b() { foo(\"t\", 4); }\n";
    let (_dir, root) = project(&[("a.rs", a.as_bytes()), ("b.rs", b.as_bytes())]);
    let (workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    let editor = open(&workbench, &root, "b.rs", cx);
    template(&search, "x[$A", cx);
    let flagged = |cx: &mut VisualTestContext| -> Vec<bool> {
        let rewrites = rewrites(&search, cx);
        rewrites.into_iter().map(|(.., flagged)| flagged).collect()
    };
    assert_eq!(flagged(cx), [true, true, true]);
    assert!(cx.debug_bounds("search-rewrite-flagged:2").is_some());
    click("search-replace-all", cx);
    assert_eq!(prompt(cx), None, "nothing to replace");
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Nothing to replace: all 3 rewrites would break the syntax")
    );
    click_row("search-replace-match", 1, cx);
    assert_eq!(read(&root, "a.rs"), a, "a flagged match alone");
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced nothing; skipped a.rs (1 match whose rewrite would break the syntax)")
    );

    // A name is needed there: numbers and strings break it.
    let a = "fn a() {\n    foo(n, 2);\n    foo(1, 2);\n}\n";
    fs::write(root.join("a.rs"), a).unwrap();
    template(&search, "{ fn $A() {} }", cx);
    assert_eq!(flagged(cx), [false, true, true]);
    click("search-replace-all", cx);
    let (question, detail) = prompt(cx).unwrap();
    assert_eq!(
        question, "Replace 1 occurrence across 1 file with “{ fn $A() {} }”?",
        "flagged matches aren't counted"
    );
    assert!(detail.contains("2 matches are skipped"), "{detail}");
    cx.simulate_prompt_answer("Replace");
    draw(cx);
    assert_eq!(
        read(&root, "a.rs"),
        "fn a() {\n    { fn n() {} };\n    foo(1, 2);\n}\n"
    );
    assert_eq!(text(&editor, cx), b);
    let outcome = status(&search, cx).unwrap();
    assert_eq!(
        outcome,
        "Replaced 1 occurrence in 1 file; skipped \
         b.rs (1 match whose rewrite would break the syntax), \
         a.rs (1 match whose rewrite would break the syntax)"
    );
}

#[gpui::test]
fn files_changed_since_the_scan_are_matched_again_and_never_edited_from_stale_ranges(
    cx: &mut TestAppContext,
) {
    let (_dir, root) = three();
    let (workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    let editor = open(&workbench, &root, "a.rs", cx);
    template(&search, SWAP, cx);
    // Since the scan: a.rs's matches move in its editor and one goes, b.rs's
    // moves on disk, and c.rs's are gone.
    edit(&editor, "// moved\nfn a() { é(); foo(x, y); }\n", cx);
    fs::write(
        root.join("b.rs"),
        "// moved\nfn b() { foo(3, 4); foo(7, 8) }\n",
    )
    .unwrap();
    let gone = "fn c() { quux(); }\n";
    fs::write(root.join("c.rs"), gone).unwrap();
    replace_all(cx);
    assert_eq!(text(&editor, cx), "// moved\nfn a() { é(); bar(y, x); }\n");
    assert_eq!(
        read(&root, "b.rs"),
        "// moved\nfn b() { bar(4, 3); bar(8, 7) }\n"
    );
    assert_eq!(read(&root, "c.rs"), gone);
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced 3 occurrences in 2 files")
    );
}

#[gpui::test]
fn a_match_changed_since_the_scan_is_not_replaced_alone(cx: &mut TestAppContext) {
    let (_dir, root) = three();
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, SWAP, cx);
    // Another match is at the first one's place.
    let changed = "fn a() {\n    foo(9, 2);\n    foo(1, 2);\n}\n";
    fs::write(root.join("a.rs"), changed).unwrap();
    click_row("search-replace-match", 1, cx);
    assert_eq!(read(&root, "a.rs"), changed);
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced nothing; skipped a.rs (the match changed since the search)")
    );
    // Searched again, it's the one the row shows.
    click_row("search-replace-match", 1, cx);
    assert_eq!(
        read(&root, "a.rs"),
        "fn a() {\n    bar(2, 9);\n    foo(1, 2);\n}\n"
    );
}

#[gpui::test]
fn a_match_whose_rewrite_only_parses_with_the_others_is_not_replaced_alone(
    cx: &mut TestAppContext,
) {
    // Both rewrites make one string of what's between them.
    let a = "fn a() { let s = foo(x) + foo(y); }\n";
    let (_dir, root) = project(&[("a.rs", a.as_bytes())]);
    let (_workbench, search, cx) = searching(cx, &root, "foo($A)");
    template(&search, "\" + $A", cx);
    click_row("search-replace-match", 1, cx);
    assert_eq!(read(&root, "a.rs"), a);
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced nothing; skipped a.rs (1 match whose rewrite would break the syntax)")
    );
    replace_all(cx);
    let all = "fn a() { let s = \" + x + \" + y; }\n";
    assert_eq!(read(&root, "a.rs"), all);
}

#[gpui::test]
fn nothing_is_replaced_until_the_new_templates_rewrites_are_in(cx: &mut TestAppContext) {
    let a = "fn a() {\n    foo(n, 2);\n    foo(1, 2);\n}\n";
    let (_dir, root) = project(&[("a.rs", a.as_bytes())]);
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, "bar($A)", cx);
    let confirm = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            search.update(cx, |search, cx| search.confirm_replace_all(window, cx))
        });
        draw(cx);
    };
    // During the debounce, with the old template's rows still there.
    let input = search.read_with(cx, |search, _| search.replace_input().clone());
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    input.update(cx, |input, cx| input.set_text("", cx));
    cx.simulate_input("{ fn $A() {} }");
    draw(cx);
    assert_eq!(rewrites(&search, cx)[0].1, "bar(n)");
    click("search-replace-all", cx);
    confirm(cx);
    assert_eq!(prompt(cx), None);
    click_row("search-replace-match", 1, cx);
    click_row("search-replace-file", 0, cx);
    assert_eq!(read(&root, "a.rs"), a);
    // Once it's out, with the new template's counts.
    settle(cx);
    confirm(cx);
    let (question, detail) = prompt(cx).unwrap();
    assert!(question.starts_with("Replace 1 occurrence across 1 file"));
    assert!(detail.contains("1 match is skipped"), "{detail}");
    cx.simulate_prompt_answer("Cancel");
    draw(cx);

    // `:Replace` sets a template, and asks once its rewrites are in; with
    // the field hidden, Replace All does too.
    cx.update(|window, cx| {
        search.update(cx, |search, cx| {
            search.confirm_replace_all_with("{ fn f$B() { $A } }".into(), window, cx)
        })
    });
    draw(cx);
    let (question, _) = prompt(cx).unwrap();
    assert!(
        question.starts_with("Replace 2 occurrences across 1 file"),
        "{question}"
    );
    cx.simulate_prompt_answer("Cancel");
    draw(cx);
    command("search.toggle_replace", &search, cx);
    confirm(cx);
    assert!(prompt(cx).is_some());
    assert_eq!(rewrites(&search, cx).len(), 2, "shown to ask about");
}

#[gpui::test]
fn flagged_matches_are_checked_again_before_replacing(cx: &mut TestAppContext) {
    let flagged = "fn a() { foo(1, 2); }\n";
    let safe = "fn a() { foo(n, 2); }\n";
    let done = "fn a() { { fn n() {} }; }\n";
    let (_dir, root) = project(&[("a.rs", flagged.as_bytes())]);
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, "{ fn $A() {} }", cx);
    assert!(rewrites(&search, cx)[0].2);
    // Safe since the scan: Replace All asks.
    fs::write(root.join("a.rs"), safe).unwrap();
    assert!(replace_all(cx).starts_with("Replace 1 occurrence across 1 file"));
    assert_eq!(read(&root, "a.rs"), done);

    // A flagged match, the same still, is safe with what's around it now.
    let around = |before: &str| format!("fn a() {{ {before}foo(m, 2); }}\n");
    fs::write(root.join("a.rs"), around("let m =\n")).unwrap();
    type_pattern(&search, "foo($A, 2)", cx);
    template(&search, "struct $A", cx);
    assert!(rewrites(&search, cx)[0].2);
    fs::write(root.join("a.rs"), around("if x {}\n")).unwrap();
    click_row("search-replace-match", 1, cx);
    assert_eq!(
        read(&root, "a.rs"),
        around("if x {}\n").replace("foo(m, 2)", "struct m")
    );
}

#[gpui::test]
fn a_multiline_match_changed_past_its_first_line_is_not_replaced_alone(cx: &mut TestAppContext) {
    let text = |argument: &str| format!("fn a() {{\n    foo(\n        {argument}\n    );\n}}\n");
    let (_dir, root) = project(&[("a.rs", text("one").as_bytes())]);
    let (_workbench, search, cx) = searching(cx, &root, "foo($_)");
    template(&search, "bar()", cx);
    fs::write(root.join("a.rs"), text("two")).unwrap();
    click_row("search-replace-match", 1, cx);
    assert_eq!(read(&root, "a.rs"), text("two"));
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("Replaced nothing; skipped a.rs (the match changed since the search)")
    );
    click_row("search-replace-match", 1, cx);
    assert_eq!(read(&root, "a.rs"), "fn a() {\n    bar();\n}\n");
}

#[gpui::test]
fn dismissed_files_stay_out_as_the_template_changes(cx: &mut TestAppContext) {
    let (_dir, root) = three();
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, "bar($A)", cx);
    let files = |cx: &mut VisualTestContext| -> Vec<String> {
        let files = search.read_with(cx, |search, _| search.results().to_vec());
        files.into_iter().map(|file| file.rel).collect()
    };
    click_row("search-dismiss", 0, cx);
    assert_eq!(files(cx), ["b.rs", "c.rs"]);
    template(&search, SWAP, cx);
    assert_eq!(files(cx), ["b.rs", "c.rs"]);
    replace_all(cx);
    assert_eq!(read(&root, "a.rs"), A_RS);
    assert_eq!(read(&root, "b.rs"), "fn b() { bar(4, 3); }\n");
    // Another pattern's results are all of its.
    type_pattern(&search, "foo($A, 2)", cx);
    assert_eq!(files(cx), ["a.rs"]);
}

#[gpui::test]
fn invalid_rewrite_template_shows_an_inline_error_and_disables_replace(cx: &mut TestAppContext) {
    let (_dir, root) = three();
    let (workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, "bar($C)", cx);
    assert_eq!(
        error(&search, cx).as_deref(),
        Some("The pattern has no metavariable of this name (column 5)")
    );
    assert!(cx.debug_bounds("search-rewrite-error").is_some(), "drawn");
    assert_eq!(rewrites(&search, cx), []);
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("4 results in 3 files"),
        "the matches stay"
    );
    // Neither the buttons nor the commands replace.
    click("search-replace-all", cx);
    assert_eq!(prompt(cx), None);
    click_row("search-replace-file", 0, cx);
    click_row("search-replace-match", 1, cx);
    let active = workbench.read_with(cx, |w, cx| w.active_editor(cx).cloned());
    assert!(
        active.is_none(),
        "a press on a disabled one isn't its row's"
    );
    command("search.focus_results", &search, cx);
    command("search.replace_in_file", &search, cx);
    let confirmed = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            search.update(cx, |search, cx| search.confirm_replace_all(window, cx))
        });
        draw(cx);
        prompt(cx).is_some()
    };
    assert!(!confirmed(cx));
    assert_eq!(read(&root, "a.rs"), A_RS);

    for (bad, reason) in [
        (
            "$_X",
            "A name starting with _ captures nothing to replace with (column 1)",
        ),
        (
            "é $$$A",
            "A name is used both as $NAME and as $$$NAME (column 3)",
        ),
    ] {
        template(&search, bad, cx);
        assert_eq!(error(&search, cx).as_deref(), Some(reason));
    }
    // Corrected, it's gone; and the pattern's own change can bring it back.
    template(&search, SWAP, cx);
    assert_eq!(error(&search, cx), None);
    type_pattern(&search, "foo($A, 2)", cx);
    assert!(error(&search, cx).is_some());
    type_pattern(&search, "foo($A, $B)", cx);
    assert_eq!(error(&search, cx), None);
    assert!(confirmed(cx));
}

#[gpui::test]
fn closed_files_keep_their_encoding_bom_and_line_endings(cx: &mut TestAppContext) {
    let bom = "\u{FEFF}foo(1, é);\r\nfn c() {\r\n    foo(\r\n        5,\r\n\r\n        6\r\n    );\r\n}\r\n";
    let (_dir, root) = project(&[("a.rs", bom.as_bytes()), ("b.rs", bom.as_bytes())]);
    let (_workbench, search, cx) = searching(cx, &root, "foo($A, $B)");
    template(&search, SWAP, cx);
    assert_eq!(status(&search, cx).as_deref(), Some("4 results in 2 files"));
    let shown: Vec<_> = (rewrites(&search, cx).into_iter())
        .map(|(_, text, _)| text)
        .collect();
    let of_a_file = ["bar(é, 1)", "bar(6, 5)"];
    assert_eq!(shown, [of_a_file, of_a_file].concat());
    // A match alone, on the line the BOM is on.
    click_row("search-replace-match", 1, cx);
    let first = "\u{FEFF}bar(é, 1);\r\n";
    let a = read(&root, "a.rs");
    assert!(a.starts_with(first), "{a:?}");
    assert_eq!(a[first.len()..], bom["\u{FEFF}foo(1, é);\r\n".len()..]);
    replace_all(cx);
    let all = format!("{first}fn c() {{\r\n    bar(6, 5);\r\n}}\r\n");
    assert_eq!(read(&root, "a.rs"), all);
    assert_eq!(read(&root, "b.rs"), all);
}

#[test]
fn the_replacer_parses_the_text_it_is_given() {
    let language = fe_syntax::language_by_name("rust").unwrap();
    let pattern = Pattern::compile(language, "foo($A, $B)").unwrap();
    let rewrite = Rewrite::compile(&pattern, SWAP).unwrap();
    let replacer = Arc::new(StructuralReplacer::new(pattern, rewrite, None));
    assert_eq!(replacer.edits(B_RS), [(9..18, "bar(4, 3)".to_owned())]);
    assert_eq!(
        replacer.edits("// foo(1, 2)\nfn b() { foo(7, 8); }"),
        [(22..31, "bar(8, 7)".to_owned())]
    );
    assert_eq!(replacer.edits("fn b() {}"), []);
}

// APFS refuses names that aren't UTF-8 (EILSEQ), so this runs on the other Unixes.
#[cfg(all(unix, not(target_os = "macos")))]
#[gpui::test]
fn a_dirty_file_no_glob_can_name_takes_none_of_the_scans_limit(cx: &mut TestAppContext) {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

    // Scanned before src/, the folder's files on disk hold more matches than
    // the limit, one of them more bytes than the scan reads, and one
    // excluded by the panel's globs.
    let (_dir, root) = project(&[("src/b.rs", B_RS.as_bytes()), ("src/c.rs", C_RS.as_bytes())]);
    let folder = root.join(OsStr::from_bytes(b"\xffdir"));
    fs::create_dir(&folder).unwrap();
    let many = format!("fn d() {{ {} }}\n", "foo(1, 2); ".repeat(50));
    let huge = format!("{many}// {}\n", "x".repeat(3 << 20));
    for (name, disk) in [("many.rs", &many), ("huge.rs", &huge), ("out.rs", &many)] {
        fs::write(folder.join(name), disk).unwrap();
    }
    let (workbench, search, cx) = searching(cx, &root, "nothing()");
    for name in ["many.rs", "huge.rs", "out.rs"] {
        let path = folder.join(name);
        let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
        draw(cx);
        let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
        edit(&editor.expect("the file opened"), "fn none() {}\n", cx);
    }
    let exclude = search.read_with(cx, |search, _| search.exclude_input().clone());
    exclude.update(cx, |input, cx| input.set_text("out.rs", cx));
    let limit = |max_matches, cx: &mut VisualTestContext| {
        search.update(cx, |search, _| {
            search.set_options(SearchOptions {
                threads: 1,
                max_matches,
            })
        });
    };
    limit(2, cx);
    type_pattern(&search, "foo($A, $B)", cx);
    assert_eq!(status(&search, cx).as_deref(), Some("2 results in 2 files"));
    limit(1, cx);
    search.update(cx, |search, cx| search.run(cx));
    draw(cx);
    let truncated = Some("Showing the first result");
    assert_eq!(status(&search, cx).as_deref(), truncated);
    let files = search.read_with(cx, |search, _| search.results().len());
    assert_eq!(files, 1);
}
