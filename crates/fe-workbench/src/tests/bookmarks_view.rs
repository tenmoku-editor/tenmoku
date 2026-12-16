//! The Explorer's Bookmarks view (`bookmarks_view.rs`, T2325) in a
//! headless workbench: its rows following the store, opening, renaming and
//! removing from it, its filter, and `bookmarks.show`.

use std::fs;

use fe_gpui::{EditorView, set_vim_enabled};
use fe_project::FsChange;
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use serde_json::json;

use super::{choose_menu_item, draw, open_root, right_click_at, run_command};
use crate::{
    Workbench,
    bookmarks::set_state_dir,
    bookmarks_view::{BookmarksView, VIEW},
};

/// A workbench on a folder of `a.txt` (lines `a1` to `a10`) and `b.txt`
/// (`one`, `two`, `three`), whose saved bookmarks are on `b.txt` line 2 and
/// `a.txt` lines 9 and 3.
struct Opened<'a> {
    _dir: tempfile::TempDir,
    _state: tempfile::TempDir,
    root: std::path::PathBuf,
    workbench: Entity<Workbench>,
    view: Entity<BookmarksView>,
    cx: &'a mut VisualTestContext,
}

fn opened(cx: &mut TestAppContext) -> Opened<'_> {
    opened_with(cx, |_| Vec::new())
}

/// [`opened`], `more` first writing more files to the root and giving
/// more saved bookmarks.
fn opened_with(
    cx: &mut TestAppContext,
    more: impl FnOnce(&std::path::Path) -> Vec<serde_json::Value>,
) -> Opened<'_> {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let a: String = (1..=10).map(|n| format!("a{n}\n")).collect();
    fs::write(root.join("a.txt"), a).unwrap();
    fs::write(root.join("b.txt"), "one\ntwo\nthree\n").unwrap();
    let state = tempfile::tempdir().unwrap();
    let file = crate::bookmarks::state_file(state.path(), &root);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut bookmarks = vec![
        json!({"path": "b.txt", "line": 2, "text": "two"}),
        json!({"path": "a.txt", "line": 9, "text": "a9"}),
        json!({"path": "a.txt", "line": 3, "text": "a3"}),
    ];
    bookmarks.extend(more(&root));
    let saved = json!({ "bookmarks": bookmarks });
    fs::write(&file, saved.to_string()).unwrap();
    let state_dir = state.path().to_owned();
    cx.update(|cx| set_state_dir(cx, Some(state_dir)));
    let (workbench, cx) = open_root(cx, &root);
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    let view = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).bookmarks().cloned()
    });
    Opened {
        _dir: dir,
        _state: state,
        root,
        workbench,
        view: view.expect("a local window has the view"),
        cx,
    }
}

fn listing(view: &Entity<BookmarksView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, _| view.listing())
}

/// Opens `name` in the pane, its editor focused.
fn open_file(o: &mut Opened<'_>, name: &str) -> Entity<EditorView> {
    super::open_file(&o.workbench, &o.root.join(name), o.cx)
}

/// The active editor's file name and its caret's row.
fn caret(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (String, u32) {
    workbench.read_with(cx, |workbench, cx| {
        let editor = workbench
            .active_editor(cx)
            .expect("a tab is shown")
            .read(cx);
        let model = editor.model();
        let name = model.path().unwrap().file_name().unwrap();
        let row = model
            .text()
            .offset_to_point(model.primary_selection().head())
            .row;
        (name.to_string_lossy().into_owned(), row)
    })
}

/// Whether the view's list has focus.
fn list_focused(view: &Entity<BookmarksView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.focus_handle(cx).is_focused(window))
}

/// Focuses the view's list, row `ix` selected.
fn focus_row(view: &Entity<BookmarksView>, ix: usize, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.focus(&view.focus_handle(cx), cx);
        view.update(cx, |view, cx| view.select_row(ix, cx));
    });
    draw(cx);
}

/// The centre of the view's row `ix`, as last drawn.
fn row_center(ix: usize, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let selector: &'static str = Box::leak(format!("bookmarks-row-{ix}").into_boxed_str());
    let bounds = cx.debug_bounds(selector);
    bounds
        .unwrap_or_else(|| panic!("row {ix} is drawn"))
        .center()
}

/// Has the workbench take in a change to `name`, as its watcher would.
fn file_changed(o: &mut Opened<'_>, name: &str) {
    let tree = o
        .workbench
        .read_with(o.cx, |workbench, _| workbench.panel().clone());
    let path = o.root.join(name);
    tree.update(o.cx, |tree, cx| {
        tree.apply_fs_changes(&[FsChange::Path(path)], cx)
    });
    draw(o.cx);
}

/// Types `text` at the start of `editor`'s file, as an edit from elsewhere.
fn type_at_start(editor: &Entity<EditorView>, text: &str, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        editor.model_mut().insert(text);
        cx.notify();
    });
    draw(cx);
}

/// Focuses the view's list on the row listed as `row`, and presses Enter.
fn enter_on(o: &mut Opened<'_>, row: &str) {
    let ix = listing(&o.view, o.cx)
        .iter()
        .position(|listed| listed == row);
    focus_row(&o.view, ix.expect("listed"), o.cx);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
}

fn field_value(field: &Entity<fe_ui::TextField>, cx: &mut VisualTestContext) -> String {
    field.read_with(cx, |field, _| field.value().to_owned())
}

fn collapsed(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<bool> {
    workbench.read_with(cx, |workbench, cx| {
        let explorer = workbench.dock().read(cx).explorer().read(cx);
        explorer.stack().read(cx).is_collapsed(VIEW)
    })
}

#[gpui::test]
fn the_view_lists_bookmarks_by_file(cx: &mut TestAppContext) {
    let mut o = opened(cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1", "two:2"]
    );

    // Toggled in an editor, a bookmark joins its file's group.
    let editor = open_file(&mut o, "a.txt");
    editor.update(o.cx, |editor, cx| {
        let offset = editor.model().text().row_start(5);
        editor.model_mut().set_cursor(offset);
        cx.notify();
    });
    run_command("bookmarks.toggle", o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 3", "a3:3", "a6:6", "a9:9", "b.txt 1", "two:2"]
    );

    // A line typed above them moves their lines.
    editor.update(o.cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        editor.model_mut().insert("new\n");
        cx.notify();
    });
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 3", "a3:4", "a6:7", "a9:10", "b.txt 1", "two:2"]
    );
}

#[gpui::test]
fn clicking_opens_and_rename_and_remove_work(cx: &mut TestAppContext) {
    let mut o = opened(cx);
    let b = open_file(&mut o, "b.txt");
    run_command("bookmarks.show", o.cx);

    // Enter on a.txt:9 opens it, the caret on its line.
    focus_row(&o.view, 2, o.cx);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert_eq!(caret(&o.workbench, o.cx), ("a.txt".to_owned(), 8));
    assert_ne!(
        o.workbench
            .read_with(o.cx, |workbench, cx| workbench.active_editor(cx).cloned()),
        Some(b)
    );

    // F2 opens a name field in its row; what's typed, then Enter, names it.
    focus_row(&o.view, 2, o.cx);
    o.cx.simulate_keystrokes("f2");
    draw(o.cx);
    let input = o.view.read_with(o.cx, |view, _| view.rename_input());
    let input = input.expect("the name field is open");
    assert!(o.cx.update(|window, cx| input.focus_handle(cx).is_focused(window)));
    o.cx.simulate_input("end");
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert!(
        o.view
            .read_with(o.cx, |view, _| view.rename_input().is_none())
    );
    assert!(list_focused(&o.view, o.cx));
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "end:9", "b.txt 1", "two:2"]
    );
    let editor = (o.workbench)
        .read_with(o.cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .unwrap();
    let glyphs = |editor: &Entity<EditorView>, cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            (editor.lane_glyphs().into_iter())
                .map(|glyph| (glyph.row, glyph.label.to_string()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        glyphs(&editor, o.cx),
        [(2, "Bookmark".to_owned()), (8, "Bookmark: end".to_owned())]
    );

    // Delete removes it, and its glyph goes.
    o.cx.simulate_keystrokes("delete");
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 1", "a3:3", "b.txt 1", "two:2"]
    );
    assert_eq!(glyphs(&editor, o.cx), [(2, "Bookmark".to_owned())]);
}

#[gpui::test]
fn filtering_narrows_the_rows(cx: &mut TestAppContext) {
    let o = opened(cx);
    run_command("bookmarks.show", o.cx);
    assert!(list_focused(&o.view, o.cx));

    // Typed, `two` leaves b.txt's bookmark, its line's text, alone.
    o.cx.simulate_keystrokes("t w o");
    draw(o.cx);
    let field = o.view.read_with(o.cx, |view, _| view.filter_input());
    let field = field.expect("the filter's field is open");
    assert_eq!(
        field.read_with(o.cx, |field, _| field.value().to_owned()),
        "two"
    );
    assert_eq!(listing(&o.view, o.cx), ["b.txt 1", "two:2"]);

    // Escape clears it, every row back.
    o.cx.simulate_keystrokes("escape");
    draw(o.cx);
    assert!(
        o.view
            .read_with(o.cx, |view, _| view.filter_input().is_none())
    );
    assert!(list_focused(&o.view, o.cx));
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1", "two:2"]
    );
}

#[gpui::test]
fn show_expands_and_focuses(cx: &mut TestAppContext) {
    let o = opened(cx);
    assert_eq!(collapsed(&o.workbench, o.cx), Some(true));
    assert!(!list_focused(&o.view, o.cx));

    run_command("bookmarks.show", o.cx);
    assert_eq!(collapsed(&o.workbench, o.cx), Some(false));
    assert!(list_focused(&o.view, o.cx));
    let selected = o.view.read_with(o.cx, |view, cx| view.selected_row(cx));
    assert_eq!(selected, Some(0));
    let shown = o.workbench.read_with(o.cx, |workbench, cx| {
        let dock = workbench.dock().read(cx);
        (dock.is_visible(), dock.active())
    });
    assert_eq!(shown, (true, crate::DockPanel::Explorer));
}

#[gpui::test]
fn a_deleted_files_bookmarks_can_only_be_removed(cx: &mut TestAppContext) {
    let o = opened(cx);
    fs::remove_file(o.root.join("b.txt")).unwrap();
    run_command("bookmarks.show", o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1 (deleted)", "two:2"]
    );

    // Enter opens nothing, and F2 no name field.
    focus_row(&o.view, 4, o.cx);
    o.cx.simulate_keystrokes("enter f2");
    draw(o.cx);
    let active = o
        .workbench
        .read_with(o.cx, |workbench, cx| workbench.active_editor(cx).cloned());
    assert!(active.is_none());
    assert!(
        o.view
            .read_with(o.cx, |view, _| view.rename_input().is_none())
    );

    // Delete removes it, and its group.
    o.cx.simulate_keystrokes("delete");
    draw(o.cx);
    assert_eq!(listing(&o.view, o.cx), ["a.txt 2", "a3:3", "a9:9"]);
}

/// Review F5: whether a file's gone follows the project's file changes
/// while the view's open, and is looked at again before an action.
#[gpui::test]
fn a_file_deleted_or_put_back_while_shown_is_noticed(cx: &mut TestAppContext) {
    let mut o = opened(cx);
    run_command("bookmarks.show", o.cx);
    fs::remove_file(o.root.join("b.txt")).unwrap();
    file_changed(&mut o, "b.txt");
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1 (deleted)", "two:2"]
    );
    fs::write(o.root.join("b.txt"), "one\ntwo\n").unwrap();
    file_changed(&mut o, "b.txt");
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1", "two:2"]
    );

    // Gone with no word from the watcher, a.txt isn't opened, and shows
    // as gone.
    fs::remove_file(o.root.join("a.txt")).unwrap();
    focus_row(&o.view, 1, o.cx);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    let active = o
        .workbench
        .read_with(o.cx, |workbench, cx| workbench.active_editor(cx).cloned());
    assert!(active.is_none());
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2 (deleted)", "a3:3", "a9:9", "b.txt 1", "two:2"]
    );
}

/// Review F1: a click or Enter on a group collapses or expands it.
#[gpui::test]
fn groups_collapse_and_expand_by_click_and_enter(cx: &mut TestAppContext) {
    let o = opened(cx);
    run_command("bookmarks.show", o.cx);
    focus_row(&o.view, 0, o.cx);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert_eq!(listing(&o.view, o.cx), ["a.txt 2", "b.txt 1", "two:2"]);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1", "two:2"]
    );

    let b = row_center(3, o.cx);
    o.cx.simulate_click(b, Modifiers::none());
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1"]
    );
    o.cx.simulate_click(b, Modifiers::none());
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:3", "a9:9", "b.txt 1", "two:2"]
    );
}

/// Review F2: the name field and the menu act on their bookmark, though
/// lines typed above it move it onto the line another had.
#[gpui::test]
fn rename_and_the_menu_follow_their_bookmark_as_it_moves(cx: &mut TestAppContext) {
    let mut o = opened(cx);
    let editor = open_file(&mut o, "a.txt");
    editor.update(o.cx, |editor, cx| {
        let offset = editor.model().text().row_start(7);
        editor.model_mut().set_cursor(offset);
        cx.notify();
    });
    run_command("bookmarks.toggle", o.cx);
    run_command("bookmarks.show", o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 3", "a3:3", "a8:8", "a9:9", "b.txt 1", "two:2"]
    );

    // Named after a line's typed above it: a9's, not a8's, now on line 9.
    focus_row(&o.view, 3, o.cx);
    o.cx.simulate_keystrokes("f2");
    draw(o.cx);
    type_at_start(&editor, "new\n", o.cx);
    assert!(
        o.view
            .read_with(o.cx, |view, _| view.rename_input().is_some())
    );
    o.cx.simulate_input("nine");
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 3", "a3:4", "a8:9", "nine:10", "b.txt 1", "two:2"]
    );

    // Removed from its menu after another line's typed: still `nine`.
    right_click_at(row_center(3, o.cx), o.cx);
    type_at_start(&editor, "newer\n", o.cx);
    choose_menu_item("Remove", o.cx);
    draw(o.cx);
    assert_eq!(
        listing(&o.view, o.cx),
        ["a.txt 2", "a3:5", "a8:10", "b.txt 1", "two:2"]
    );
}

/// Review F3: a click in the name field keeps it open, and with vim on,
/// `j` and `k` are typed in it, not the list's moves, nor is Up.
#[gpui::test]
fn the_name_field_keeps_its_clicks_and_keys(cx: &mut TestAppContext) {
    let o = opened(cx);
    o.cx.update(|_, cx| set_vim_enabled(cx, true));
    run_command("bookmarks.show", o.cx);
    focus_row(&o.view, 1, o.cx);
    o.cx.simulate_keystrokes("f2");
    draw(o.cx);
    let field = o.view.read_with(o.cx, |view, _| view.rename_input());
    let field = field.expect("the name field is open");

    let bounds = o.cx.debug_bounds("bookmarks-rename").expect("drawn");
    o.cx.simulate_click(bounds.center(), Modifiers::none());
    draw(o.cx);
    assert!(
        o.view
            .read_with(o.cx, |view, _| view.rename_input().is_some())
    );
    assert!(o.cx.update(|window, cx| field.focus_handle(cx).is_focused(window)));

    o.cx.simulate_keystrokes("j k up");
    draw(o.cx);
    assert_eq!(field_value(&field, o.cx), "jk");
    let selected = o.view.read_with(o.cx, |view, cx| view.selected_row(cx));
    assert_eq!(selected, Some(1));
}

/// Review F6 and F7: typing with a filter kept goes on in its field, and
/// Collapse All clears it, collapsing every group.
#[gpui::test]
fn a_kept_filter_types_on_and_collapse_all_clears_it(cx: &mut TestAppContext) {
    let o = opened(cx);
    run_command("bookmarks.show", o.cx);
    o.cx.simulate_keystrokes("a enter");
    draw(o.cx);
    assert!(list_focused(&o.view, o.cx));
    assert_eq!(listing(&o.view, o.cx), ["a.txt 2", "a3:3", "a9:9"]);

    o.cx.simulate_keystrokes("9");
    draw(o.cx);
    let field = o.view.read_with(o.cx, |view, _| view.filter_input());
    let field = field.expect("the filter's field is open");
    assert!(o.cx.update(|window, cx| field.focus_handle(cx).is_focused(window)));
    assert_eq!(field_value(&field, o.cx), "a9");
    assert_eq!(listing(&o.view, o.cx), ["a.txt 2", "a9:9"]);

    let view = o.view.clone();
    o.cx.update(|window, cx| view.update(cx, |view, cx| view.collapse_all(window, cx)));
    draw(o.cx);
    assert!(
        o.view
            .read_with(o.cx, |view, _| view.filter_input().is_none())
    );
    assert!(list_focused(&o.view, o.cx));
    assert_eq!(listing(&o.view, o.cx), ["a.txt 2", "b.txt 1"]);
}

/// Review F4: a bookmark in a Markdown file shown rendered opens its
/// source at the line, as the pane's own opens at a place do.
#[gpui::test]
fn a_rendered_markdown_files_bookmark_shows_its_source(cx: &mut TestAppContext) {
    let mut o = opened_with(cx, |root| {
        fs::write(root.join("notes.md"), "# Notes\n\none\ntwo\nthree\n").unwrap();
        vec![json!({"path": "notes.md", "line": 4, "text": "one"})]
    });
    open_file(&mut o, "notes.md");
    let workbench = o.workbench.clone();
    o.cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.toggle_markdown_preview(window, cx)
        })
    });
    draw(o.cx);
    let pane = o
        .workbench
        .read_with(o.cx, |workbench, _| workbench.pane().clone());
    let rendered =
        |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.shown_preview().is_some());
    assert!(rendered(o.cx));

    run_command("bookmarks.show", o.cx);
    enter_on(&mut o, "one:4");
    assert!(!rendered(o.cx));
    assert_eq!(caret(&o.workbench, o.cx), ("notes.md".to_owned(), 3));
}

/// Review F4: a bookmark in a file too large to edit opens it in its
/// viewer at the line.
#[gpui::test]
fn a_large_files_bookmark_opens_its_viewer_at_the_line(cx: &mut TestAppContext) {
    // Every row the same length, so a row is its offset over that.
    const ROW: usize = "line 000000\n".len();
    let mut o = opened_with(cx, |root| {
        crate::loader::test_support::lower_threshold(root, 1024, false);
        let text: String = (0..300).map(|row| format!("line {row:06}\n")).collect();
        fs::write(root.join("big.log"), text).unwrap();
        vec![json!({"path": "big.log", "line": 150, "text": "line 000149"})]
    });
    run_command("bookmarks.show", o.cx);
    enter_on(&mut o, "line 000149:150");
    let pane = o
        .workbench
        .read_with(o.cx, |workbench, _| workbench.pane().clone());
    let viewer = pane.read_with(o.cx, |pane, _| {
        pane.tabs()[pane.active().expect("a tab")].viewer().cloned()
    });
    let viewer = viewer.expect("big.log opens in its viewer");
    // The viewer goes to the line once its index, built on a thread of its
    // own and polled on the clock, reaches it.
    let row =
        |cx: &mut VisualTestContext| viewer.read_with(cx, |viewer, _| viewer.model().head()) / ROW;
    for _ in 0..500 {
        if row(o.cx) == 149 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        o.cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        draw(o.cx);
    }
    assert_eq!(row(o.cx), 149);
}
