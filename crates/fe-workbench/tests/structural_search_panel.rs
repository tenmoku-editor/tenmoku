//! The Search panel's structural mode in a workbench window, through the
//! crate's public API: Structural on, a pattern typed into its field, and
//! once the debounce is out the matches' count in the status line; a
//! pattern that doesn't compile clears them, and Structural off searches
//! the query as text again.

use std::{fs, time::Duration};

use fe_gpui::{EditorSettings, EditorTheme, EditorView};
use fe_workbench::{Launch, SearchPanel, Workbench};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

/// Longer than the pattern's debounce.
const PAST_DEBOUNCE: Duration = Duration::from_millis(200);

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

fn pattern_field(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Entity<EditorView> {
    let editor = search.read_with(cx, |search, _| search.structural_pattern().cloned());
    editor.expect("Structural has been on")
}

/// Types `text` in place of the pattern, then waits out the debounce.
fn type_pattern(search: &Entity<SearchPanel>, text: &str, cx: &mut VisualTestContext) {
    pattern_field(search, cx).update(cx, |view, cx| {
        let model = view.model_mut();
        model.select_all();
        model.insert(text);
        cx.notify();
    });
    cx.run_until_parked();
    cx.executor().advance_clock(PAST_DEBOUNCE);
    draw(cx);
}

fn status(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) -> Option<String> {
    search.read_with(cx, |search, _| {
        search.status().map(|(text, _)| text.to_string())
    })
}

#[gpui::test]
fn a_structural_search_runs_as_the_pattern_is_typed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let a = "fn a() {\n    x.unwrap();\n    y.unwrap();\n}\n";
    fs::write(root.join("src/a.rs"), a).unwrap();
    fs::write(root.join("src/b.rs"), "fn b() { z.unwrap() }\n").unwrap();
    fs::write(root.join("notes.txt"), "w.unwrap()\n").unwrap();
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
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    let search = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).search().clone()
    });

    search.update(cx, |search, cx| search.set_structural(true, cx));
    draw(cx);
    type_pattern(&search, "$X.unwrap()", cx);
    assert_eq!(status(&search, cx).as_deref(), Some("3 results in 2 files"));

    type_pattern(&search, "$X.unwrap(", cx);
    assert_eq!(status(&search, cx), None, "the error is under the field");

    type_pattern(&search, "unwrap()", cx);
    search.update(cx, |search, cx| search.set_structural(false, cx));
    draw(cx);
    assert_eq!(
        status(&search, cx).as_deref(),
        Some("4 results in 3 files"),
        "as text, notes.txt too"
    );
}
