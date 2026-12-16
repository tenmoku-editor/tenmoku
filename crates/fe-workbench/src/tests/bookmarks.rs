//! Bookmarks (`bookmarks.rs`, T2521) in a headless workbench: the
//! commands at the caret, the gutter's glyphs, edits and saves moving
//! them, the state file read back by a second app as a restart would, and
//! vim's marks left alone.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use fe_gpui::{EditorSettings, EditorTheme, EditorView, LaneGlyphKind, set_vim_enabled};
use fe_project::FsChange;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln_l10n::tr;
use serde_json::{Value, json};

use super::{draw, open_file, open_root, run_command, toasts};
use crate::{
    Launch, Workbench,
    bookmarks::{BookmarkStore, NAME_PROMPT, set_state_dir, state_file},
};

const TEXT: &str = "zero\none\ntwo\nthree\nfour\nfive\n";

/// A workbench on a folder holding `a.txt` with [`TEXT`], showing it, its
/// bookmarks kept under `state`.
struct Opened<'a> {
    _dir: tempfile::TempDir,
    root: PathBuf,
    path: PathBuf,
    workbench: Entity<Workbench>,
    editor: Entity<EditorView>,
    store: Entity<BookmarkStore>,
    cx: &'a mut VisualTestContext,
}

fn opened<'a>(cx: &'a mut TestAppContext, state: &Path) -> Opened<'a> {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let path = root.join("a.txt");
    fs::write(&path, TEXT).unwrap();
    let (workbench, editor, cx) = open_window(cx, &root, &path, state);
    let store = cx
        .update(|_, cx| workbench.update(cx, |workbench, cx| workbench.bookmark_store(cx)))
        .expect("rooted");
    Opened {
        _dir: dir,
        root,
        path,
        workbench,
        editor,
        store,
        cx,
    }
}

/// A window on `root` showing `path`, its editor focused.
fn open_window<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    path: &Path,
    state: &Path,
) -> (
    Entity<Workbench>,
    Entity<EditorView>,
    &'a mut VisualTestContext,
) {
    let state = state.to_owned();
    cx.update(|cx| set_state_dir(cx, Some(state)));
    let (workbench, cx) = open_root(cx, root);
    let editor = open_file(&workbench, path, cx);
    (workbench, editor, cx)
}

/// The editor's lane glyphs, as (row, label), each a Bookmark.
fn glyphs(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<(u32, String)> {
    editor.read_with(cx, |editor, _| {
        (editor.lane_glyphs().into_iter())
            .map(|glyph| {
                assert_eq!(glyph.kind, LaneGlyphKind::Bookmark);
                (glyph.row, glyph.label.to_string())
            })
            .collect()
    })
}

/// The project's bookmarks, as (path, line on disk, name).
fn listed(
    store: &Entity<BookmarkStore>,
    cx: &mut VisualTestContext,
) -> Vec<(String, u32, Option<String>)> {
    store.read_with(cx, |store, _| {
        (store.all().into_iter())
            .map(|bookmark| {
                let path = super::slashed(bookmark.path.to_string_lossy());
                (path, bookmark.line, bookmark.name)
            })
            .collect()
    })
}

/// Puts the caret at the start of `row`.
fn caret_to(editor: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| {
        let offset = editor.model().text().row_start(row);
        editor.model_mut().set_cursor(offset);
        cx.notify();
    });
    draw(cx);
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

/// Presses `keys` (undo or redo) until the editor holds `text`.
fn undo_until(
    editor: &Entity<EditorView>,
    keys: &str,
    text_then: &str,
    cx: &mut VisualTestContext,
) {
    for _ in 0..8 {
        if text(editor, cx) == text_then {
            return;
        }
        cx.simulate_keystrokes(keys);
        draw(cx);
    }
    assert_eq!(text(editor, cx), text_then);
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Names the bookmark at the caret `name` in Add Named Bookmark…'s prompt,
/// over the name it shows, `shown`.
fn name_it(name: &str, shown: &str, cx: &mut VisualTestContext) {
    run_command("bookmarks.add_named", cx);
    for _ in shown.chars() {
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_input(name);
    cx.simulate_keystrokes("enter");
    draw(cx);
}

fn prompt_shown(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    workbench.read_with(cx, |workbench, cx| {
        workbench.shell().read(cx).modals().read(cx).modal() == Some(NAME_PROMPT)
    })
}

#[gpui::test]
fn toggle_names_and_persists(cx: &mut TestAppContext, restarted: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let o = opened(cx, state.path());
    let file = state_file(state.path(), &o.root);
    assert_eq!(
        file,
        state
            .path()
            .join("bookmarks")
            .join(format!("{}.json", kiln::core::layout::layout_key(&o.root)))
    );

    caret_to(&o.editor, 3, o.cx);
    run_command("bookmarks.toggle", o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark".to_owned())]);
    assert_eq!(listed(&o.store, o.cx), [("a.txt".to_owned(), 4, None)]);

    // Named in the prompt, which asks with no name.
    run_command("bookmarks.add_named", o.cx);
    assert!(prompt_shown(&o.workbench, o.cx));
    o.cx.simulate_input("setup");
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert!(!prompt_shown(&o.workbench, o.cx));
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark: setup".to_owned())]);
    let named = ("a.txt".to_owned(), 4, Some("setup".to_owned()));
    assert_eq!(listed(&o.store, o.cx), std::slice::from_ref(&named));
    assert_eq!(
        read_json(&file),
        json!({"bookmarks": [{"path": "a.txt", "line": 4, "name": "setup", "text": "three"}]})
    );
    let names: Vec<_> = (fs::read_dir(file.parent().unwrap()).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [file.file_name().unwrap()], "no temporary file left");

    // A second app, as after a restart, reads it back: listed, and drawn
    // once the file opens.
    let (_, editor, cx) = open_window(restarted, &o.root, &o.path, state.path());
    let store = cx.update(|_, cx| BookmarkStore::for_root(&o.root, cx));
    assert_eq!(listed(&store, cx), [named]);
    assert_eq!(glyphs(&editor, cx), [(3, "Bookmark: setup".to_owned())]);

    // An empty name makes it unnamed.
    caret_to(&editor, 3, cx);
    name_it("", "setup", cx);
    assert_eq!(glyphs(&editor, cx), [(3, "Bookmark".to_owned())]);
    assert_eq!(
        read_json(&file),
        json!({"bookmarks": [{"path": "a.txt", "line": 4, "text": "three"}]})
    );
}

#[gpui::test]
fn bookmarks_follow_edits_and_saves(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let o = opened(cx, state.path());
    let file = state_file(state.path(), &o.root);
    caret_to(&o.editor, 3, o.cx);
    run_command("bookmarks.toggle", o.cx);

    // Two lines typed above: the glyph moves with its text, the line on
    // disk stays.
    caret_to(&o.editor, 0, o.cx);
    o.cx.simulate_input("a\nb\n");
    draw(o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(5, "Bookmark".to_owned())]);
    assert_eq!(listed(&o.store, o.cx), [("a.txt".to_owned(), 4, None)]);
    assert_eq!(read_json(&file)["bookmarks"][0]["line"], 4);

    // Undo moves it back, and redo down again.
    let typed = text(&o.editor, o.cx);
    undo_until(&o.editor, "cmd-z", TEXT, o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark".to_owned())]);
    undo_until(&o.editor, "cmd-shift-z", &typed, o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(5, "Bookmark".to_owned())]);

    // Saving writes its new line.
    let editor = o.editor.clone();
    o.cx.update(|window, cx| editor.update(cx, |editor, cx| editor.save(window, cx)))
        .detach();
    draw(o.cx);
    assert_eq!(listed(&o.store, o.cx), [("a.txt".to_owned(), 6, None)]);
    assert_eq!(
        read_json(&file),
        json!({"bookmarks": [{"path": "a.txt", "line": 6, "text": "three"}]})
    );

    // More edits, then closing without saving: the saved line stays.
    caret_to(&o.editor, 0, o.cx);
    o.cx.simulate_input("c\n");
    draw(o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(6, "Bookmark".to_owned())]);
    let pane = o
        .workbench
        .read_with(o.cx, |workbench, _| workbench.pane().clone());
    o.cx.update(|window, cx| pane.update(cx, |pane, cx| pane.close_active(window, cx)));
    draw(o.cx);
    o.cx.simulate_prompt_answer("Discard");
    draw(o.cx);
    assert_eq!(listed(&o.store, o.cx), [("a.txt".to_owned(), 6, None)]);
    assert_eq!(read_json(&file)["bookmarks"][0]["line"], 6);
    let editor = open_file(&o.workbench, &o.path, o.cx);
    assert_eq!(glyphs(&editor, o.cx), [(5, "Bookmark".to_owned())]);

    // A save that leaves the line where it was still takes its text.
    caret_to(&editor, 5, o.cx);
    o.cx.simulate_input("my ");
    draw(o.cx);
    o.cx.update(|window, cx| editor.update(cx, |editor, cx| editor.save(window, cx)))
        .detach();
    draw(o.cx);
    assert_eq!(
        read_json(&file),
        json!({"bookmarks": [{"path": "a.txt", "line": 6, "text": "my three"}]})
    );
}

#[gpui::test]
fn outside_the_root_and_remote_answer_a_message(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let o = opened(cx, state.path());
    let message = tr!("workbench-bookmarks-outside").to_string();
    assert_eq!(
        message,
        "Only files in the project folder can be bookmarked"
    );

    // One in the project, which none of the below touches.
    caret_to(&o.editor, 2, o.cx);
    run_command("bookmarks.toggle", o.cx);
    let kept = [("a.txt".to_owned(), 3, None)];

    // An untitled buffer: each command says so, and changes nothing.
    run_command("workbench.new_file", o.cx);
    refused_everywhere(&o.workbench, &message, o.cx);
    assert_eq!(listed(&o.store, o.cx), kept);

    // A file outside the root.
    let outside = tempfile::tempdir().unwrap();
    let other = dunce::canonicalize(outside.path()).unwrap().join("b.txt");
    fs::write(&other, TEXT).unwrap();
    let editor = open_file(&o.workbench, &other, o.cx);
    refused_everywhere(&o.workbench, &message, o.cx);
    assert_eq!(glyphs(&editor, o.cx), []);
    assert_eq!(listed(&o.store, o.cx), kept);

    // A window with no root.
    let launch = Launch {
        root: None,
        file: Some((other, None)),
    };
    let window = o.cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(o.cx).unwrap();
    let mut no_root = VisualTestContext::from_window(window.into(), o.cx);
    no_root.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(&mut no_root);
    assert!(no_root.update(|_, cx| workbench.update(cx, |w, cx| w.bookmark_store(cx)).is_none()));
    run_command("bookmarks.toggle", &mut no_root);
    assert_eq!(toasts(&workbench, &mut no_root), [message]);
}

/// Runs each bookmark command: each says `message`, asks nothing and opens
/// no prompt.
fn refused_everywhere(workbench: &Entity<Workbench>, message: &str, cx: &mut VisualTestContext) {
    for id in [
        "bookmarks.toggle",
        "bookmarks.add_named",
        "bookmarks.clear_file",
        "bookmarks.clear_all",
    ] {
        dismiss_toasts(workbench, cx);
        run_command(id, cx);
        assert_eq!(toasts(workbench, cx), [message], "{id}");
        assert!(!prompt_shown(workbench, cx), "{id}");
        assert!(!cx.has_pending_prompt(), "{id}");
    }
}

/// Takes the window's toasts away.
fn dismiss_toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.update(cx, |layer, cx| layer.dismiss_all(cx));
    draw(cx);
}

/// Writes `text` to `path` as another program would, its modified time
/// moved on so the change shows however coarse the clock, and has the
/// workbench take it in.
fn rewrite(o: &mut Opened, text: &str) {
    static LATER: AtomicU64 = AtomicU64::new(1);
    fs::write(&o.path, text).unwrap();
    let later = Duration::from_secs(10 * LATER.fetch_add(1, Ordering::Relaxed));
    let file = fs::File::options().write(true).open(&o.path).unwrap();
    file.set_modified(SystemTime::now() + later).unwrap();
    let panel = o
        .workbench
        .read_with(o.cx, |workbench, _| workbench.panel().clone());
    let path = o.path.clone();
    panel.update(o.cx, |panel, cx| {
        panel.apply_fs_changes(&[FsChange::Path(path)], cx)
    });
    draw(o.cx);
}

/// Review F1/F2: a reload replacing the rows around a bookmarked row
/// keeps its glyph on it, and so does its undo; one under an open name
/// prompt closes the prompt, which named nothing.
#[gpui::test]
fn a_reload_around_a_bookmark_keeps_its_glyph(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let mut o = opened(cx, state.path());
    caret_to(&o.editor, 3, o.cx);
    run_command("bookmarks.toggle", o.cx);

    // First and last rows changed: one edit across `three`.
    let reloaded = "ZERO\none\ntwo\nthree\nfour\nFIVE\n";
    rewrite(&mut o, reloaded);
    assert_eq!(text(&o.editor, o.cx), reloaded);
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark".to_owned())]);
    undo_until(&o.editor, "cmd-z", TEXT, o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark".to_owned())]);
    assert_eq!(listed(&o.store, o.cx), [("a.txt".to_owned(), 4, None)]);

    // The name prompt closes when the file changes under it (saved first,
    // so the file reloads).
    let editor = o.editor.clone();
    o.cx.update(|window, cx| editor.update(cx, |editor, cx| editor.save(window, cx)))
        .detach();
    draw(o.cx);
    run_command("bookmarks.add_named", o.cx);
    assert!(prompt_shown(&o.workbench, o.cx));
    o.cx.simulate_input("setup");
    rewrite(&mut o, &format!("new\n{TEXT}"));
    assert!(!prompt_shown(&o.workbench, o.cx));
    assert_eq!(glyphs(&o.editor, o.cx), [(4, "Bookmark".to_owned())]);
    let names: Vec<_> = (o.store.read_with(o.cx, |store, _| store.all()).into_iter())
        .map(|bookmark| bookmark.name)
        .collect();
    assert_eq!(names, [None]);
}

#[gpui::test]
fn clear_file_and_clear_all(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let o = opened(cx, state.path());
    let other = o.root.join("b").join("c.txt");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, TEXT).unwrap();
    caret_to(&o.editor, 1, o.cx);
    run_command("bookmarks.toggle", o.cx);
    caret_to(&o.editor, 4, o.cx);
    run_command("bookmarks.toggle", o.cx);
    let c = open_file(&o.workbench, &other, o.cx);
    caret_to(&c, 2, o.cx);
    run_command("bookmarks.toggle", o.cx);
    let all = [
        ("a.txt".to_owned(), 2, None),
        ("a.txt".to_owned(), 5, None),
        ("b/c.txt".to_owned(), 3, None),
    ];
    assert_eq!(listed(&o.store, o.cx), all);

    // Toggle again removes it.
    run_command("bookmarks.toggle", o.cx);
    assert_eq!(listed(&o.store, o.cx), all[..2]);
    run_command("bookmarks.toggle", o.cx);

    // Clear in File: only the active file's.
    run_command("bookmarks.clear_file", o.cx);
    assert_eq!(glyphs(&c, o.cx), []);
    assert_eq!(listed(&o.store, o.cx), all[..2]);
    run_command("bookmarks.toggle", o.cx);

    // Clear All asks first: Cancel keeps them.
    run_command("bookmarks.clear_all", o.cx);
    assert!(o.cx.has_pending_prompt());
    o.cx.simulate_prompt_answer(&tr!("workbench-bookmarks-cancel"));
    draw(o.cx);
    assert_eq!(listed(&o.store, o.cx), all);
    run_command("bookmarks.clear_all", o.cx);
    assert!(o.cx.has_pending_prompt());
    o.cx.simulate_prompt_answer(&tr!("workbench-bookmarks-clear-all-button"));
    draw(o.cx);
    assert_eq!(listed(&o.store, o.cx), []);
    assert_eq!(glyphs(&c, o.cx), []);
    assert_eq!(glyphs(&o.editor, o.cx), []);
    let file = state_file(state.path(), &o.root);
    assert_eq!(read_json(&file), json!({"bookmarks": []}));
}

#[gpui::test]
fn vim_marks_are_untouched(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let o = opened(cx, state.path());
    o.cx.update(|_, cx| set_vim_enabled(cx, true));
    draw(o.cx);
    let editor = o.editor.clone();
    let row = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            let model = editor.model();
            (model
                .text()
                .offset_to_point(model.primary_selection().head()))
            .row
        })
    };

    // `ma` on row 1, then a bookmark on row 3.
    o.cx.simulate_keystrokes("g g j m a j j");
    draw(o.cx);
    assert_eq!(row(o.cx), 3);
    run_command("bookmarks.toggle", o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark".to_owned())]);

    // `'a` still goes to the mark.
    o.cx.simulate_keystrokes("g g ' a");
    draw(o.cx);
    assert_eq!(row(o.cx), 1);

    // `:marks` lists only `a` of the lettered marks.
    o.cx.simulate_keystrokes(":");
    o.cx.simulate_input("marks");
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    let picker = (o.workbench)
        .read_with(o.cx, |workbench, cx| workbench.vim_pick(cx))
        .expect(":marks shows its picker");
    let rows = picker.read_with(o.cx, |picker, _| picker.delegate.rows());
    let lettered: Vec<&Vec<String>> = (rows.iter())
        .filter(|row| row[0].chars().all(|c| c.is_ascii_alphabetic()))
        .collect();
    assert_eq!(
        lettered,
        [&vec!["a".to_owned(), "2".into(), "0".into(), "one".into()]]
    );
    o.cx.simulate_keystrokes("escape escape");
    draw(o.cx);

    // And the bookmark is as it was.
    assert_eq!(glyphs(&o.editor, o.cx), [(3, "Bookmark".to_owned())]);
    assert_eq!(listed(&o.store, o.cx), [("a.txt".to_owned(), 4, None)]);
}

/// Another window of the app on `root`, with no file open.
fn another_window(
    root: &Path,
    cx: &mut VisualTestContext,
) -> (Entity<Workbench>, VisualTestContext) {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(&mut cx);
    (workbench, cx)
}

#[gpui::test]
fn another_window_goes_to_the_line_in_its_own_buffer(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let o = opened(cx, state.path());
    caret_to(&o.editor, 3, o.cx);
    run_command("bookmarks.toggle", o.cx);
    // Unsaved lines above it, in this window's buffer alone.
    o.editor.update(o.cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        editor.model_mut().insert("new\nnewer\n");
        cx.notify();
    });
    draw(o.cx);
    assert_eq!(glyphs(&o.editor, o.cx), [(5, "Bookmark".to_owned())]);

    for by_picker in [false, true] {
        let (workbench, mut cx) = another_window(&o.root, o.cx);
        match by_picker {
            false => run_command("bookmarks.next", &mut cx),
            true => {
                run_command("bookmarks.list", &mut cx);
                cx.simulate_keystrokes("enter");
                draw(&mut cx);
            }
        }
        let editor = workbench
            .read_with(&cx, |workbench, cx| workbench.active_editor(cx).cloned())
            .expect("opened");
        let row = editor.read_with(&cx, |editor, _| {
            let model = editor.model();
            let head = model.primary_selection().head();
            model.text().offset_to_point(head).row
        });
        assert_eq!(row, 3, "by picker: {by_picker}");
    }
}
