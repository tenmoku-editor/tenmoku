//! The Search panel's structural mode (structural_search.rs): the toggle
//! and its exclusivity, the language chip and its menu, the pattern's runs
//! as it's typed, its inline error, the match rows, dirty buffers matched
//! from memory (only those the scan would take, sharing its match limit,
//! and only a local window's), a remote window's, Down in the pattern, and
//! the text search back once it's off.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme, commands::RunCommand};
use fe_project::{FileMatches, SearchOptions};
use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext,
    WindowHandle, WindowOptions,
};

use crate::{
    Launch, SearchPanel, Workbench,
    dock::DockOp,
    search_panel::{
        ShownRow,
        structural_search::{DEBOUNCE, MatchedFile, languages, match_line},
    },
    status_bar::language_label,
    tests::draw,
};

/// `a.rs`: two matches of `$X.unwrap()`, the second over three lines.
const A_RS: &str =
    "fn main() {\n    let x = foo.unwrap();\n    bar(\n        1,\n    ).unwrap();\n}\n";
/// `b.rs`: one match.
const B_RS: &str = "fn b() { y.unwrap() }\n";

/// A workbench on a project of `files`, by path from its root, with the
/// Search panel shown, searching on one thread so results come in path
/// order; and the root.
fn project<'a>(
    cx: &'a mut TestAppContext,
    files: &[(&str, &str)],
) -> (
    tempfile::TempDir,
    PathBuf,
    Entity<Workbench>,
    Entity<SearchPanel>,
    &'a mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for (rel, text) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let (workbench, cx) = crate::tests::open_root(cx, &root);
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_dock_op(DockOp::ShowSearch, window, cx)
        })
    });
    let search = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).search().clone()
    });
    search.update(cx, |search, _| {
        search.set_options(SearchOptions {
            threads: 1,
            ..SearchOptions::default()
        })
    });
    draw(cx);
    (dir, root, workbench, search, cx)
}

/// Runs search panel command `id` with the panel focused, as its key would.
fn command(id: &str, search: &Entity<SearchPanel>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&search.focus_handle(cx), cx));
    let stack = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("search_panel"));
    let run = RunCommand(Invocation::of(id).unwrap().context(stack));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Puts `text` in the pattern field as typing it would, without waiting
/// out the debounce.
fn type_pattern(search: &Entity<SearchPanel>, text: &str, cx: &mut VisualTestContext) {
    let editor = search.read_with(cx, |search, _| search.structural_pattern().cloned());
    let editor = editor.expect("Structural has been on");
    editor.update(cx, |view, cx| {
        let model = view.model_mut();
        model.select_all();
        model.insert(text);
        cx.notify();
    });
    cx.run_until_parked();
}

/// Waits out the debounce, and what the run it starts sends.
fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(DEBOUNCE);
    draw(cx);
}

/// Turns Structural on and runs `pattern`, as typed.
fn structural(search: &Entity<SearchPanel>, pattern: &str, cx: &mut VisualTestContext) {
    search.update(cx, |search, cx| search.set_structural(true, cx));
    draw(cx);
    type_pattern(search, pattern, cx);
    settle(cx);
}

fn rows(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Vec<ShownRow> {
    search.read_with(cx, |search, _| search.shown_rows())
}

fn file(rel: &str, matches: usize) -> ShownRow {
    ShownRow::File(rel.into(), matches)
}

fn line(number: u64, preview: &str, highlight: std::ops::Range<usize>) -> ShownRow {
    ShownRow::Line(number, preview.into(), vec![highlight])
}

fn status(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Option<String> {
    search.read_with(cx, |search, _| search.status_text())
}

/// Opens `path` in the active pane and puts `text` in its editor, unsaved.
fn edit(workbench: &Entity<Workbench>, path: &Path, text: &str, cx: &mut VisualTestContext) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    editor.expect("the file opened").update(cx, |view, cx| {
        let model = view.model_mut();
        model.select_all();
        model.insert(text);
        cx.notify();
    });
    draw(cx);
}

/// Opens `path` in `window`'s active pane and puts `text` in its editor,
/// unsaved: [`edit`] for a window other than the test's.
fn edit_in(window: WindowHandle<Workbench>, path: &Path, text: &str, cx: &mut VisualTestContext) {
    let path = path.to_owned();
    cx.update(|_, cx| {
        window
            .update(cx, |workbench, window, cx| {
                let pane = workbench.pane().clone();
                pane.update(cx, |pane, cx| pane.open(path, window, cx));
            })
            .unwrap();
    });
    draw(cx);
    cx.update(|_, cx| {
        let editor = window.read(cx).unwrap().active_editor(cx).cloned();
        editor.expect("the file opened").update(cx, |view, cx| {
            let model = view.model_mut();
            model.select_all();
            model.insert(text);
            cx.notify();
        });
    });
    draw(cx);
}

/// A remote window on `root`: an ssh location over this machine's hosts,
/// so a search reading this machine's files would find its files.
fn remote_window(root: &Path, cx: &mut VisualTestContext) -> WindowHandle<Workbench> {
    let location = ProjectLocation::parse(&format!("ssh://neon{}", root.display())).unwrap();
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let window = cx.update(|_, cx| {
        cx.open_window(WindowOptions::default(), |window, cx| {
            cx.new(|cx| {
                let theme = EditorTheme::default_dark(cx);
                let (hosts, settings) = (crate::local_hosts(), EditorSettings::default());
                Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
            })
        })
        .unwrap()
    });
    draw(cx);
    window
}

#[gpui::test]
fn structural_toggle_turns_regex_and_whole_word_off_and_back(cx: &mut TestAppContext) {
    let (_dir, _root, _workbench, search, cx) = project(cx, &[("src/a.rs", A_RS)]);
    let options = |cx: &mut VisualTestContext| search.read_with(cx, |s, _| s.structural_options());
    command("search.toggle_regex", &search, cx);
    command("search.toggle_whole_word", &search, cx);
    assert_eq!(options(cx), (true, true, false));
    command("search.toggle_structural", &search, cx);
    assert_eq!(
        options(cx),
        (false, false, true),
        "Structural turns them off"
    );
    assert!(
        cx.debug_bounds("search-pattern-field").is_some(),
        "the pattern field takes the query's place"
    );
    command("search.toggle_structural", &search, cx);
    assert_eq!(options(cx), (true, true, false), "and back as they were");
    assert!(cx.debug_bounds("search-pattern-field").is_none());

    // Turning Regex on turns Structural off, and Whole Word stays off.
    command("search.toggle_whole_word", &search, cx);
    command("search.toggle_regex", &search, cx);
    command("search.toggle_structural", &search, cx);
    assert_eq!(options(cx), (false, false, true));
    command("search.toggle_regex", &search, cx);
    assert_eq!(options(cx), (true, false, false));
    // Whole Word does the same.
    command("search.toggle_regex", &search, cx);
    command("search.toggle_structural", &search, cx);
    command("search.toggle_whole_word", &search, cx);
    assert_eq!(options(cx), (false, true, false));
}

#[gpui::test]
fn language_chip_defaults_to_the_active_editors_language_and_the_picker_lists_language_names(
    cx: &mut TestAppContext,
) {
    let (_dir, root, workbench, search, cx) = project(cx, &[("a.go", "package a\n")]);
    let language =
        |cx: &mut VisualTestContext| search.read_with(cx, |s, _| s.structural_language());
    search.update(cx, |search, cx| search.set_structural(true, cx));
    draw(cx);
    assert_eq!(language(cx), "rust", "with no editor active");
    search.update(cx, |search, cx| search.set_structural(false, cx));

    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = root.join("a.go");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    search.update(cx, |search, cx| search.set_structural(true, cx));
    draw(cx);
    assert_eq!(language(cx), "go", "the active editor's");

    let chip = cx.debug_bounds("search-language-chip").expect("the chip");
    cx.simulate_click(chip.center(), Modifiers::none());
    draw(cx);
    let items = search.read_with(cx, |s, _| s.language_menu_items());
    let items = items.expect("the chip opens the menu");
    let mut names: Vec<&str> = fe_syntax::language_names().collect();
    names.sort_by_key(|name| language_label(name).to_lowercase());
    let labels: Vec<String> = (names.iter())
        .map(|name| language_label(name).to_string())
        .collect();
    assert_eq!(items, labels, "every language, by label");
    assert!(items.contains(&"Rust".to_owned()) && items.contains(&"Go".to_owned()));
    assert!(cx.debug_bounds("search-language-menu").is_some());

    // Picking one by its keys keeps it over the active editor's: the
    // highlight starts on Go.
    let at = |language| (languages().iter()).position(|(name, _)| *name == language);
    let (go, rust) = (at("go").unwrap(), at("rust").unwrap());
    let key = if rust > go { "down" } else { "up" };
    for _ in 0..rust.abs_diff(go) {
        cx.simulate_keystrokes(key);
    }
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(search.read_with(cx, |s, _| s.language_menu_items()), None);
    assert_eq!(language(cx), "rust");
    search.update(cx, |search, cx| search.set_structural(false, cx));
    search.update(cx, |search, cx| search.set_structural(true, cx));
    assert_eq!(language(cx), "rust", "picked, it stays");
}

#[gpui::test]
fn structural_search_lists_matches_grouped_by_file_with_the_first_line_highlighted(
    cx: &mut TestAppContext,
) {
    let files = [
        ("src/a.rs", A_RS),
        ("src/b.rs", B_RS),
        ("notes.txt", "foo.unwrap()\n"),
    ];
    let (_dir, _root, _workbench, search, cx) = project(cx, &files);
    structural(&search, "$X.unwrap()", cx);
    assert_eq!(
        rows(&search, cx),
        [
            file("src/a.rs", 2),
            line(2, "    let x = foo.unwrap();", 12..24),
            line(3, "    bar(", 4..8),
            file("src/b.rs", 1),
            line(1, "fn b() { y.unwrap() }", 9..19),
        ]
    );
    let more = search.read_with(cx, |s, _| s.more_lines_shown());
    assert_eq!(more, [None, None, Some(2), None, None], "+2 lines");
    assert_eq!(status(&search, cx).as_deref(), Some("3 results in 2 files"));
}

#[gpui::test]
fn typing_a_new_pattern_cancels_the_running_scan_and_ignores_stale_batches(
    cx: &mut TestAppContext,
) {
    let files = [("src/a.rs", A_RS), ("src/b.rs", B_RS)];
    let (_dir, root, _workbench, search, cx) = project(cx, &files);
    structural(&search, "$X.unwrap()", cx);
    let before = rows(&search, cx);
    assert_eq!(before.len(), 5);
    let (flag, old) = search.read_with(cx, |s, _| (s.cancel_flag(), s.generation()));
    assert!(!flag.load(Ordering::Relaxed));

    type_pattern(&search, "foo.$M()", cx);
    assert!(
        flag.load(Ordering::Relaxed),
        "the edit stops the scan at once"
    );
    // A batch the old scan was still sending is dropped.
    let stale = |cx: &mut VisualTestContext| {
        let stale = MatchedFile {
            file: FileMatches {
                path: root.join("stale.rs"),
                rel: "stale.rs".into(),
                lines: vec![match_line("stale.unwrap()", 1, 0, 0, 14)],
            },
            more: vec![0],
        };
        search.update(cx, |s, cx| s.append_structural_batch(old, vec![stale], cx));
    };
    stale(cx);
    assert_eq!(
        rows(&search, cx),
        before,
        "nothing of the old run's is added"
    );

    // Not yet: the pattern runs once the debounce is out.
    cx.executor().advance_clock(DEBOUNCE / 2);
    draw(cx);
    assert_eq!(rows(&search, cx), before);
    type_pattern(&search, "foo.$METHOD()", cx);
    cx.executor().advance_clock(DEBOUNCE / 2);
    draw(cx);
    assert_eq!(rows(&search, cx), before, "each edit restarts the wait");
    settle(cx);
    let after = [
        file("src/a.rs", 1),
        line(2, "    let x = foo.unwrap();", 12..24),
    ];
    assert_eq!(rows(&search, cx), after);
    stale(cx);
    assert_eq!(rows(&search, cx), after);
}

#[gpui::test]
fn a_pattern_that_does_not_parse_shows_an_inline_error_under_the_field_and_clears_the_results(
    cx: &mut TestAppContext,
) {
    let (_dir, _root, _workbench, search, cx) = project(cx, &[("src/a.rs", A_RS)]);
    structural(&search, "$X.unwrap()", cx);
    assert!(!rows(&search, cx).is_empty());
    assert!(cx.debug_bounds("search-pattern-error").is_none());

    type_pattern(&search, "$X.unwrap(", cx);
    settle(cx);
    assert_eq!(rows(&search, cx), [], "the results are cleared");
    assert_eq!(
        search.read_with(cx, |s, _| s.pattern_compiled()),
        Some(false)
    );
    let error = search.read_with(cx, |s, _| s.pattern_error_shown());
    let error = error.expect("an error under the field");
    assert!(
        error.starts_with("The pattern doesn't parse as Rust (line 1, column "),
        "{error}"
    );
    let field = cx.debug_bounds("search-pattern-field").expect("the field");
    let shown = cx
        .debug_bounds("search-pattern-error")
        .expect("the error is drawn");
    assert!(shown.top() >= field.bottom(), "under the field");
    assert_eq!(status(&search, cx), None, "no status line besides it");

    // A where line that isn't a constraint says so, by its line.
    type_pattern(&search, "$X.unwrap()\nwhere\n$X: colour=red", cx);
    settle(cx);
    let error = search
        .read_with(cx, |s, _| s.pattern_error_shown())
        .unwrap();
    assert!(
        error.starts_with("This where line isn't a constraint (line 3, column "),
        "{error}"
    );

    type_pattern(&search, "$X.unwrap()", cx);
    settle(cx);
    assert_eq!(search.read_with(cx, |s, _| s.pattern_error_shown()), None);
    assert!(cx.debug_bounds("search-pattern-error").is_none());
    assert_eq!(rows(&search, cx).len(), 3);
}

#[gpui::test]
fn dirty_open_buffers_are_matched_from_memory_not_from_disk(cx: &mut TestAppContext) {
    let files = [
        ("a.go", "package a\n\nfunc a() {\n\tdisk.Close()\n}\n"),
        ("b.go", "package b\n"),
        ("c.go", "package c\n\nfunc c() {\n\tsaved.Close()\n}\n"),
    ];
    let (_dir, root, workbench, search, cx) = project(cx, &files);
    // a.go no longer holds its match, b.go has one, unsaved; c.go is open
    // but clean, so its file is scanned.
    edit(
        &workbench,
        &root.join("a.go"),
        "package a\n\nfunc a() {}\n",
        cx,
    );
    edit(
        &workbench,
        &root.join("b.go"),
        "package b\n\nfunc b() {\n\tmemory.Close()\n}\n",
        cx,
    );
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = root.join("c.go");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    structural(&search, "$X.Close()", cx);
    assert_eq!(search.read_with(cx, |s, _| s.structural_language()), "go");
    assert_eq!(
        rows(&search, cx),
        [
            file("b.go", 1),
            line(4, "\tmemory.Close()", 1..15),
            file("c.go", 1),
            line(4, "\tsaved.Close()", 1..14),
        ]
    );
}

#[gpui::test]
fn turning_structural_off_restores_the_ordinary_text_search_results_for_the_same_query(
    cx: &mut TestAppContext,
) {
    let files = [
        ("src/a.rs", A_RS),
        ("src/b.rs", B_RS),
        ("notes.txt", "foo.unwrap()\n"),
    ];
    let (_dir, _root, _workbench, search, cx) = project(cx, &files);
    let query = search.read_with(cx, |s, _| s.input().clone());
    query.update(cx, |input, cx| input.insert("unwrap()", cx));
    search.update(cx, |s, cx| s.run(cx));
    draw(cx);
    let text = rows(&search, cx);
    assert!(text.contains(&file("notes.txt", 1)), "{text:?}");
    let summary = status(&search, cx);

    search.update(cx, |s, cx| s.set_structural(true, cx));
    draw(cx);
    let pattern = search.read_with(cx, |s, cx| s.pattern_text(cx));
    assert_eq!(pattern, "unwrap()", "the query is the pattern");
    assert_ne!(rows(&search, cx), text, "the pattern's matches");

    search.update(cx, |s, cx| s.set_structural(false, cx));
    draw(cx);
    assert_eq!(
        query.read_with(cx, |input, _| input.text().to_owned()),
        "unwrap()"
    );
    assert_eq!(rows(&search, cx), text);
    assert_eq!(status(&search, cx), summary);
}

#[gpui::test]
fn a_dirty_buffer_is_matched_only_if_the_scan_would_take_its_file(cx: &mut TestAppContext) {
    let files = [
        ("src/a.rs", B_RS),
        ("src/gen.rs", "fn g() {}\n"),
        ("src/ignored.rs", "fn i() {}\n"),
        ("src/kept.rs", "fn k() {}\n"),
        ("tests/t.rs", "fn t() {}\n"),
        (".gitignore", "ignored.rs\n"),
    ];
    let (_dir, root, workbench, search, cx) = project(cx, &files);
    // Each gets a match, unsaved: gen.rs is excluded, ignored.rs ignored,
    // tests/t.rs not included; kept.rs is taken.
    for (rel, name) in [
        ("src/gen.rs", "g"),
        ("src/ignored.rs", "i"),
        ("src/kept.rs", "k"),
        ("tests/t.rs", "t"),
    ] {
        let text = format!("fn {name}() {{ m.unwrap() }}\n");
        edit(&workbench, &root.join(rel), &text, cx);
    }
    let (include, exclude) = search.read_with(cx, |s, _| {
        (s.include_input().clone(), s.exclude_input().clone())
    });
    include.update(cx, |input, cx| input.insert("src/**", cx));
    exclude.update(cx, |input, cx| input.insert("gen.rs", cx));
    structural(&search, "$X.unwrap()", cx);
    assert_eq!(
        rows(&search, cx),
        [
            file("src/kept.rs", 1),
            line(1, "fn k() { m.unwrap() }", 9..19),
            file("src/a.rs", 1),
            line(1, "fn b() { y.unwrap() }", 9..19),
        ]
    );
}

#[gpui::test]
fn dirty_buffers_and_the_scan_share_one_match_limit(cx: &mut TestAppContext) {
    let three = "fn a() { p.unwrap(); q.unwrap(); r.unwrap(); }\n";
    let files = [("a.rs", three), ("b.rs", B_RS), ("c.rs", B_RS)];
    let (_dir, root, workbench, search, cx) = project(cx, &files);
    search.update(cx, |search, _| {
        search.set_options(SearchOptions {
            threads: 1,
            max_matches: 2,
        })
    });
    // a.rs's three matches on disk don't count: its one in memory does.
    edit(
        &workbench,
        &root.join("a.rs"),
        "fn a() { m.unwrap() }\n",
        cx,
    );
    structural(&search, "$X.unwrap()", cx);
    assert_eq!(
        rows(&search, cx),
        [
            file("a.rs", 1),
            line(1, "fn a() { m.unwrap() }", 9..19),
            file("b.rs", 1),
            line(1, "fn b() { y.unwrap() }", 9..19),
        ]
    );
    let truncated = Some("Showing the first 2 results");
    assert_eq!(
        status(&search, cx).as_deref(),
        truncated,
        "c.rs's is left out"
    );

    // Past the limit in memory, the buffer's matches are cut there.
    edit(&workbench, &root.join("a.rs"), three, cx);
    search.update(cx, |search, cx| search.run(cx));
    draw(cx);
    let shown = rows(&search, cx);
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert_eq!(shown[0], file("a.rs", 2));
    assert_eq!(status(&search, cx).as_deref(), truncated);
}

#[gpui::test]
fn a_remote_window_searches_no_files_and_its_dirty_buffers_stay_its_own(cx: &mut TestAppContext) {
    let (_dir, root, _workbench, search, cx) = project(cx, &[("a.rs", B_RS)]);
    let remote = remote_window(&root, cx);
    edit_in(
        remote,
        &root.join("a.rs"),
        "fn b() { remote.unwrap() }\n",
        cx,
    );

    // This window searches its own files, not the remote one's buffer.
    structural(&search, "$X.unwrap()", cx);
    assert_eq!(
        rows(&search, cx),
        [file("a.rs", 1), line(1, "fn b() { y.unwrap() }", 9..19)]
    );

    // The remote window's files aren't this machine's: nothing is read.
    let remote_search = cx.update(|_, cx| {
        let workbench = remote.read(cx).unwrap();
        workbench.dock().read(cx).search().clone()
    });
    structural(&remote_search, "$X.unwrap()", cx);
    assert_eq!(rows(&remote_search, cx), []);
    assert_eq!(
        status(&remote_search, cx).as_deref(),
        Some("Structural search isn't available in remote windows yet")
    );
}

#[gpui::test]
fn down_moves_down_the_patterns_lines_then_to_the_results(cx: &mut TestAppContext) {
    let (_dir, _root, _workbench, search, cx) = project(cx, &[("src/b.rs", B_RS)]);
    structural(&search, "$X.unwrap()\n", cx);
    assert!(!rows(&search, cx).is_empty());
    let editor = search.read_with(cx, |s, _| s.structural_pattern().cloned().unwrap());
    let in_pattern = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| editor.focus_handle(cx).is_focused(window))
    };
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_keystrokes("up");
    draw(cx);
    cx.simulate_keystrokes("down");
    draw(cx);
    assert!(
        in_pattern(cx),
        "Down from the first line moves to the second"
    );
    let caret = editor.read_with(cx, |view, _| view.model().primary_selection().head());
    assert_eq!(caret, "$X.unwrap()\n".len());
    cx.simulate_keystrokes("down");
    draw(cx);
    assert!(
        !in_pattern(cx),
        "Down from the last line moves to the results"
    );
}

#[gpui::test]
fn down_moves_down_a_soft_wrapped_last_line_before_the_results(cx: &mut TestAppContext) {
    let args: Vec<String> = (1..=12).map(|n| format!("argument_number_{n}")).collect();
    let call = format!("long_function_name({})", args.join(", "));
    let source = format!("fn b() {{ {call}; }}\n");
    let (_dir, _root, _workbench, search, cx) = project(cx, &[("src/b.rs", &source)]);
    structural(&search, &call, cx);
    assert!(!rows(&search, cx).is_empty());
    let editor = search.read_with(cx, |s, _| s.structural_pattern().cloned().unwrap());
    let display_rows = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |view, _| {
            let model = view.model();
            let head = model.primary_selection().head();
            (
                model.display().row_for_offset(head),
                model.display().row_count(),
            )
        })
    };
    let (row, count) = display_rows(cx);
    assert!(count > 1, "the pattern's one line wraps");
    assert_eq!(row, count - 1);
    let in_pattern = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| editor.focus_handle(cx).is_focused(window))
    };
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_keystrokes("up");
    draw(cx);
    assert_eq!(display_rows(cx), (count - 2, count), "up a wrapped row");
    cx.simulate_keystrokes("down");
    draw(cx);
    assert!(
        in_pattern(cx),
        "Down to the line's last row stays in the pattern"
    );
    assert_eq!(display_rows(cx), (count - 1, count));
    cx.simulate_keystrokes("down");
    draw(cx);
    assert!(
        !in_pattern(cx),
        "Down from its last row moves to the results"
    );
}

// APFS refuses names that aren't UTF-8 (EILSEQ), so this runs on the other Unixes.
#[cfg(all(unix, not(target_os = "macos")))]
#[gpui::test]
fn a_dirty_buffer_whose_path_is_not_utf8_is_matched_from_memory(cx: &mut TestAppContext) {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

    let (_dir, root, workbench, search, cx) = project(cx, &[("src/b.rs", B_RS)]);
    // Folders whose names aren't UTF-8, at the root and in src/. (A file
    // name that isn't has no language by path, so the scan doesn't take
    // it either.)
    let mut paths = Vec::new();
    for folder in [
        root.join(OsStr::from_bytes(b"\xffdir")),
        root.join("src").join(OsStr::from_bytes(b"caf\xe9")),
    ] {
        fs::create_dir(&folder).unwrap();
        paths.push(folder.join("c.rs"));
    }
    for path in &paths {
        fs::write(path, "fn a() { disk.unwrap(); disk.unwrap(); }\n").unwrap();
        edit(&workbench, path, "fn a() { memory.unwrap() }\n", cx);
    }
    structural(&search, "$X.unwrap()", cx);
    let mut shown = rows(&search, cx);
    // The dirty buffers' batch first, in their order; then the scan's.
    let memory = line(1, "fn a() { memory.unwrap() }", 9..24);
    assert_eq!(
        shown.drain(..4).collect::<Vec<_>>(),
        [
            file("\u{FFFD}dir/c.rs", 1),
            memory.clone(),
            file("src/caf\u{FFFD}/c.rs", 1),
            memory,
        ],
        "from memory, not disk"
    );
    assert_eq!(
        shown,
        [file("src/b.rs", 1), line(1, "fn b() { y.unwrap() }", 9..19)],
        "the disk's matches in their files dropped"
    );
    assert_eq!(status(&search, cx).as_deref(), Some("3 results in 3 files"));
}

#[test]
fn a_long_lines_preview_holds_the_match() {
    let text = format!("{}needle()", "x".repeat(1000));
    let row = match_line(&text, 7, 40, 1000, 8);
    assert_eq!(row.line_number, 7);
    assert_eq!(row.ranges.len(), 1);
    assert_eq!(row.ranges[0], 1000..1008);
    assert!(row.preview.len() <= 512);
    let start = row.preview_start;
    assert_eq!(&row.preview[1000 - start..1008 - start], "needle()");
}
