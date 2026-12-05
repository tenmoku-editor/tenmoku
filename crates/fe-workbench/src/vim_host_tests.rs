//! Vim's file and window commands typed on the status bar's line, run as
//! fastedit's: `:w` saves, `:q` closes a tab or gives `E37`, never with
//! the Discard/Cancel prompt, a window's last tab closing closes it, and
//! `:wa`, `:qa` and `:e` act on the line's window and pane.

use std::path::{Path, PathBuf};

use fe_buffer::Buffer;
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_editor::EditorModel;
use fe_gpui::{
    EditorSettings, EditorTheme, EditorView, commands::RunCommand, set_vim_enabled, set_vim_remaps,
};
use fe_vim::{Remap, RemapMode};
use gpui::{
    AnyWindowHandle, Entity, Focusable as _, SharedString, TestAppContext, VisualTestContext,
};

use crate::{Launch, StatusItem, StatusSide, Workbench};

const TEXT: &str = "one\n";
const E37: &str = "E37: No write since last change (add ! to override)";

/// Writes `files`, each holding [`TEXT`], in `dir`.
pub(super) fn write(dir: &Path, files: &[&str]) {
    for file in files {
        std::fs::write(dir.join(file), TEXT).unwrap();
    }
}

/// A window of a workbench rooted at `root`, active, showing `files` from
/// it opened in order, the last focused, with vim on.
pub(super) fn window(
    cx: &mut TestAppContext,
    root: &Path,
    files: &[&str],
) -> (Entity<Workbench>, VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    for file in files {
        open(&workbench, root.join(file), cx);
    }
    cx.update(|_, cx| set_vim_enabled(cx, true));
    draw(cx);
    (workbench, vcx)
}

/// Opens `path` in the active pane, focused.
fn open(workbench: &Entity<Workbench>, path: PathBuf, cx: &mut VisualTestContext) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
}

pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Types `:{line}` and Enter.
pub(super) fn ex(line: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(":");
    cx.simulate_input(line);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

fn run(id: &str, cx: &mut VisualTestContext) {
    let run = RunCommand(
        Invocation::of(id)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

pub(super) fn active(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("a tab is shown")
}

fn focused(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| editor.focus_handle(cx).is_focused(window))
}

pub(super) fn dirty(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    editor.read_with(cx, |editor, _| editor.model().is_dirty())
}

/// Each pane's tabs, by file name.
fn tabs(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<Vec<String>> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.pane_group(cx).panes().iter())
            .map(|pane| {
                (pane.read(cx).tabs().iter())
                    .map(|tab| fe_gpui::pane_item::file_name(tab.path.as_deref()))
                    .collect()
            })
            .collect()
    })
}

/// The vim message the status bar draws.
pub(super) fn message(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<SharedString> {
    draw(cx);
    let bar = workbench.read_with(cx, |workbench, _| workbench.status_bar().clone());
    bar.read_with(cx, |bar, _| bar.drawn(StatusSide::Left))
        .into_iter()
        .find(|(id, _)| id == StatusItem::VIM_MESSAGE)
        .map(|(_, text)| text)
}

/// Forgets the vim message shown.
#[cfg(unix)]
fn message_clear(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    if let Some(editor) = editor {
        cx.update(|_, cx| editor.update(cx, |editor, cx| editor.set_vim_message("", cx)));
    }
}

fn prompt(cx: &mut VisualTestContext) -> Option<String> {
    cx.pending_prompt().map(|(question, _)| question)
}

fn window_open(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.windows().contains(&window))
}

fn handle(cx: &mut VisualTestContext) -> AnyWindowHandle {
    cx.update(|window, _| window.window_handle())
}

fn on_disk(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[gpui::test]
fn tab_commands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, &["keep.txt", "a.txt", "b.txt", "c.txt", "d.txt"]);
    let (workbench, mut vcx) = window(cx, root, &["keep.txt", "a.txt"]);
    let cx = &mut vcx;

    // :w saves.
    let a = active(&workbench, cx);
    cx.simulate_keystrokes("x");
    assert!(dirty(&a, cx));
    ex("w", cx);
    assert!(!dirty(&a, cx));
    assert_eq!(on_disk(&root.join("a.txt")), "ne\n");
    assert_eq!(message(&workbench, cx), None);

    // :q on a dirty tab: E37, with no prompt.
    cx.simulate_keystrokes("x");
    ex("q", cx);
    assert_eq!(message(&workbench, cx).as_deref(), Some(E37));
    assert_eq!(prompt(cx), None);
    assert_eq!(tabs(&workbench, cx), [["keep.txt", "a.txt"]]);

    // :q! discards.
    ex("q!", cx);
    assert_eq!(prompt(cx), None);
    assert_eq!(tabs(&workbench, cx), [["keep.txt"]]);
    assert_eq!(on_disk(&root.join("a.txt")), "ne\n");

    // :wq saves and closes.
    open(&workbench, root.join("b.txt"), cx);
    cx.simulate_keystrokes("x");
    ex("wq", cx);
    assert_eq!(on_disk(&root.join("b.txt")), "ne\n");
    assert_eq!(tabs(&workbench, cx), [["keep.txt"]]);

    // :x on a clean tab closes it without writing.
    let c = root.join("c.txt");
    open(&workbench, c.clone(), cx);
    let written = std::fs::metadata(&c).unwrap().modified().unwrap();
    ex("x", cx);
    assert_eq!(tabs(&workbench, cx), [["keep.txt"]]);
    assert_eq!(std::fs::metadata(&c).unwrap().modified().unwrap(), written);

    // A dirty tab another pane shows closes on :q: its changes live on.
    open(&workbench, root.join("d.txt"), cx);
    cx.simulate_keystrokes("x");
    run("pane.split_right", cx);
    let split = active(&workbench, cx);
    assert!(focused(&split, cx));
    assert_eq!(
        tabs(&workbench, cx),
        [vec!["keep.txt", "d.txt"], vec!["d.txt"]]
    );
    ex("q", cx);
    assert_eq!(prompt(cx), None);
    assert_eq!(tabs(&workbench, cx), [["keep.txt", "d.txt"]]);
    assert!(dirty(&active(&workbench, cx), cx));

    // :w on an untitled tab.
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.add(EditorModel::new(Buffer::new("new"), None), cx);
            let ix = pane.tabs().len() - 1;
            pane.activate(ix, window, cx);
        })
    });
    draw(cx);
    ex("w", cx);
    assert_eq!(
        message(&workbench, cx).as_deref(),
        Some("E32: No file name")
    );
}

#[gpui::test]
fn last_tab_closes_its_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    let (other, mut other_cx) = window(cx, root, &["b.txt", "c.txt"]);
    let other_window = handle(&mut other_cx);

    let (_, mut vcx) = window(cx, root, &["a.txt"]);
    let closing = handle(&mut vcx);
    ex("q", &mut vcx);
    assert!(!window_open(closing, cx));
    assert!(window_open(other_window, cx));
    assert_eq!(tabs(&other, &mut other_cx), [["b.txt", "c.txt"]]);

    // A dirty last tab gives E37 like any; :q! closes the window.
    let (workbench, mut vcx) = window(cx, root, &["d.txt"]);
    let window = handle(&mut vcx);
    vcx.simulate_keystrokes("x");
    ex("q", &mut vcx);
    assert_eq!(message(&workbench, &mut vcx).as_deref(), Some(E37));
    assert_eq!(prompt(&mut vcx), None);
    assert!(window_open(window, cx));
    ex("q!", &mut vcx);
    assert_eq!(prompt(&mut other_cx), None);
    assert!(!window_open(window, cx));
    assert!(window_open(other_window, cx));
    assert_eq!(on_disk(&root.join("d.txt")), TEXT);
}

#[gpui::test]
fn window_commands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, &["a.txt", "b.txt", "c.txt", "d.txt", "other.txt"]);
    let (second, mut second_cx) = window(cx, root, &["d.txt"]);
    let second_window = handle(&mut second_cx);
    second_cx.simulate_keystrokes("x");
    let (workbench, mut vcx) = window(cx, root, &["a.txt", "b.txt", "c.txt"]);
    let first_window = handle(&mut vcx);
    let cx1 = &mut vcx;

    // :wa saves this window's dirty tabs only.
    let pane = workbench.read_with(cx1, |workbench, _| workbench.pane().clone());
    let activate = |ix: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.activate(ix, window, cx)));
        draw(cx);
    };
    activate(0, cx1);
    cx1.simulate_keystrokes("x");
    activate(1, cx1);
    cx1.simulate_keystrokes("x");
    activate(2, cx1);
    ex("wa", cx1);
    assert_eq!(on_disk(&root.join("a.txt")), "ne\n");
    assert_eq!(on_disk(&root.join("b.txt")), "ne\n");
    assert_eq!(on_disk(&root.join("d.txt")), TEXT);
    assert!(dirty(&active(&second, &mut second_cx), &mut second_cx));
    assert_eq!(message(&workbench, cx1), None);

    // :qa with a dirty tab closes nothing.
    activate(1, cx1);
    cx1.simulate_keystrokes("x");
    ex("qa", cx1);
    assert_eq!(message(&workbench, cx1).as_deref(), Some(E37));
    activate(2, cx1);
    ex("qa", cx1);
    let e162 = "E162: No write since last change for buffer \"b.txt\"";
    assert_eq!(message(&workbench, cx1).as_deref(), Some(e162));
    assert_eq!(prompt(cx1), None);
    assert_eq!(tabs(&workbench, cx1), [["a.txt", "b.txt", "c.txt"]]);

    // :e opens files in the tab's pane, by path.
    ex("e other.txt", cx1);
    draw(cx1);
    let editor = active(&workbench, cx1);
    let path = |editor: &Entity<EditorView>, cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| editor.model().path().map(Path::to_owned))
    };
    assert_eq!(path(&editor, cx1), Some(root.join("other.txt")));
    assert_eq!(
        editor.read_with(cx1, |editor, _| editor.model().text().to_string()),
        TEXT
    );
    let elsewhere = tempfile::tempdir().unwrap();
    let absolute = elsewhere.path().join("abs.txt");
    std::fs::write(&absolute, TEXT).unwrap();
    ex(&format!("e {}", absolute.display()), cx1);
    draw(cx1);
    assert_eq!(path(&active(&workbench, cx1), cx1), Some(absolute));
    ex("e missing.txt", cx1);
    draw(cx1);
    let missing = active(&workbench, cx1);
    assert_eq!(path(&missing, cx1), Some(root.join("missing.txt")));
    assert_eq!(
        missing.read_with(cx1, |editor, _| editor.model().text().to_string()),
        ""
    );
    assert!(!root.join("missing.txt").exists());
    assert_eq!(
        tabs(&workbench, cx1),
        [[
            "a.txt",
            "b.txt",
            "c.txt",
            "other.txt",
            "abs.txt",
            "missing.txt"
        ]]
    );
    for line in ["e", "e!"] {
        ex(line, cx1);
        let reload = "Not supported yet: reloading a file from disk";
        assert_eq!(message(&workbench, cx1).as_deref(), Some(reload), ":{line}");
    }

    // :qa! closes only its window, discarding.
    ex("qa!", &mut second_cx);
    assert_eq!(prompt(cx1), None);
    assert!(!window_open(second_window, cx));
    assert!(window_open(first_window, cx));
    assert_eq!(on_disk(&root.join("d.txt")), TEXT);

    // :qa with nothing dirty closes its window.
    ex("wa", cx1);
    ex("qa", cx1);
    assert_eq!(prompt(cx1), None);
    assert!(!window_open(first_window, cx));
}

/// Makes saving `path` fail: a directory takes the file's place.
fn break_save(path: &Path) {
    std::fs::remove_file(path).unwrap();
    std::fs::create_dir(path).unwrap();
}

#[gpui::test]
#[cfg(unix)]
fn edit_follows_the_filesystem(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::create_dir_all(outside.join("sub")).unwrap();
    write(&root, &["a.txt", "file.txt"]);
    std::fs::write(outside.join("file.txt"), "outside\n").unwrap();
    std::os::unix::fs::symlink(outside.join("sub"), root.join("link")).unwrap();
    let (workbench, mut vcx) = window(cx, &root, &["a.txt"]);
    let cx = &mut vcx;

    // `..` leaves the folder the link leads to, not the one holding it.
    ex("e link/../file.txt", cx);
    draw(cx);
    let editor = active(&workbench, cx);
    let opened = editor.read_with(cx, |editor, _| editor.model().path().map(Path::to_owned));
    let outside = dunce::canonicalize(&outside).unwrap();
    assert_eq!(opened, Some(outside.join("file.txt")));
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.model().text().to_string()),
        "outside\n"
    );

    // Every step before a `..`, a `.` or a trailing slash must be a
    // directory: a missing one, a file and a dangling link are errors, and
    // open no tab, even for an open file or a missing final one.
    std::os::unix::fs::symlink(root.join("gone"), root.join("dangling")).unwrap();
    let tabs_before = tabs(&workbench, cx);
    for line in [
        "e missing/../file.txt",
        "e a.txt/../file.txt",
        "e dangling/../file.txt",
        "e file.txt/",
        "e a.txt/",
        "e a.txt/.",
        "e new.txt/",
        "e missing/",
    ] {
        message_clear(&workbench, cx);
        ex(line, cx);
        draw(cx);
        let shown = message(&workbench, cx).unwrap_or_default();
        assert!(shown.starts_with("Can't open"), ":{line}: {shown}");
        assert_eq!(tabs(&workbench, cx), tabs_before, ":{line}");
    }
    assert!(!root.join("new.txt").exists());
}

#[gpui::test]
#[cfg(unix)]
fn edit_reuses_a_tab_through_a_symlinked_root(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir_all(real.join("sub")).unwrap();
    write(&real, &["a.txt"]);
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let (workbench, mut vcx) = window(cx, &alias, &["a.txt"]);
    let cx = &mut vcx;
    cx.simulate_keystrokes("x");
    let editor = active(&workbench, cx);
    assert!(dirty(&editor, cx));

    // `sub/..` resolves through real/, yet the dirty tab is the one used.
    ex("e sub/../a.txt", cx);
    draw(cx);
    assert_eq!(tabs(&workbench, cx), [["a.txt"]]);
    assert_eq!(active(&workbench, cx), editor);

    // So is a missing final file, once a tab holds it.
    ex("e new.txt", cx);
    draw(cx);
    cx.simulate_keystrokes("i x escape");
    let new = active(&workbench, cx);
    ex("e sub/../a.txt", cx);
    draw(cx);
    ex("e sub/../new.txt", cx);
    draw(cx);
    assert_eq!(tabs(&workbench, cx), [["a.txt", "new.txt"]]);
    assert_eq!(active(&workbench, cx), new);
}

#[gpui::test]
fn failed_saves_keep_the_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, &["a.txt", "b.txt", "c.txt"]);
    let (workbench, mut vcx) = window(cx, root, &["a.txt", "b.txt", "c.txt"]);
    let cx = &mut vcx;
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let activate = |ix: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.activate(ix, window, cx)));
        draw(cx);
    };
    let failed = |cx: &mut VisualTestContext| {
        let shown = message(&workbench, cx).expect("a save error");
        assert!(!shown.is_empty());
        shown
    };

    // :w, :wq and a dirty :x each keep the dirty tab, with the error.
    for (line, file) in [("w", "a.txt"), ("wq", "b.txt"), ("x", "c.txt")] {
        let ix = ["a.txt", "b.txt", "c.txt"].iter().position(|f| *f == file);
        activate(ix.unwrap(), cx);
        let editor = active(&workbench, cx);
        cx.simulate_keystrokes("x");
        break_save(&root.join(file));
        ex(line, cx);
        let error = failed(cx);
        assert_ne!(error.as_ref(), E37, ":{line}");
        assert!(dirty(&editor, cx), ":{line}");
        assert_eq!(prompt(cx), None, ":{line}");
        assert_eq!(
            tabs(&workbench, cx),
            [["a.txt", "b.txt", "c.txt"]],
            ":{line}"
        );
    }
}

#[gpui::test]
fn write_all_reports_the_first_failure(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("sub")).unwrap();
    write(root, &["a.txt", "sub/c.txt", "b.txt", "d.txt"]);
    // The first pane holds a.txt and sub/c.txt; the split holds a view of
    // sub/c.txt, then b.txt, d.txt and an untitled buffer.
    let (workbench, mut vcx) = window(cx, root, &["a.txt", "sub/c.txt"]);
    let cx = &mut vcx;
    let first = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    for ix in 0..2 {
        cx.update(|window, cx| first.update(cx, |pane, cx| pane.activate(ix, window, cx)));
        draw(cx);
        cx.simulate_keystrokes("x");
    }
    run("pane.split_right", cx);
    let second = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    assert_ne!(first, second);
    for file in ["b.txt", "d.txt"] {
        open(&workbench, root.join(file), cx);
        cx.simulate_keystrokes("x");
    }
    // An untitled dirty buffer, last in pane order.
    cx.update(|window, cx| {
        second.update(cx, |pane, cx| {
            pane.add(EditorModel::new(Buffer::new("new"), None), cx);
            let ix = pane.tabs().len() - 1;
            pane.activate(ix, window, cx);
        })
    });
    draw(cx);
    cx.simulate_keystrokes("x");
    // b.txt (second pane) fails as a directory; sub/c.txt (first pane)
    // fails differently, its folder being gone.
    break_save(&root.join("b.txt"));
    std::fs::remove_dir_all(root.join("sub")).unwrap();

    ex("wa", cx);
    draw(cx);
    // sub/c.txt fails first in pane order; a.txt and d.txt are saved.
    let shown = message(&workbench, cx).expect("a save error");
    assert!(!shown.contains("Is a directory"), "{shown}");
    assert!(!shown.starts_with("E141"), "{shown}");
    assert_eq!(on_disk(&root.join("a.txt")), "ne\n");
    assert_eq!(on_disk(&root.join("d.txt")), "ne\n");
    assert_eq!(prompt(cx), None);
    // Buffers, not tabs: sub/c.txt is shown in both panes.
    let dirty_buffers = workbench.read_with(cx, |workbench, cx| {
        let mut dirty = std::collections::BTreeSet::new();
        for pane in workbench.pane_group(cx).panes() {
            for tab in pane.read(cx).tabs() {
                if tab.editor().unwrap().read(cx).model().is_dirty() {
                    dirty.insert(tab.path.clone());
                }
            }
        }
        dirty.len()
    });
    assert_eq!(dirty_buffers, 3);

    // Fix sub/c.txt: now b.txt, in the later pane, is the message.
    std::fs::create_dir(root.join("sub")).unwrap();
    ex("wa", cx);
    draw(cx);
    let shown = message(&workbench, cx).expect("a save error");
    assert!(shown.contains("Is a directory"), "{shown}");
    assert_eq!(on_disk(&root.join("sub/c.txt")), "ne\n");

    // With only the untitled one left failing, it is the message.
    std::fs::remove_dir(root.join("b.txt")).unwrap();
    ex("wa", cx);
    let shown = message(&workbench, cx).expect("an error");
    assert!(shown.starts_with("E141"), "{shown}");
    assert_eq!(on_disk(&root.join("b.txt")), "ne\n");
}

#[path = "vim_read_tests.rs"]
mod read_tests;

#[gpui::test]
fn read_puts_the_cursor_on_the_last_blank_of_a_blank_first_line(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("a.txt"), "a\nb\n").unwrap();
    std::fs::write(root.join("f.txt"), "  \t\nx\n").unwrap();
    let (workbench, mut vcx) = window(cx, root, &["a.txt"]);
    let cx = &mut vcx;
    let a = active(&workbench, cx);

    ex("r f.txt", cx);
    let cursor = a.read_with(cx, |a, _| {
        let model = a.model();
        let point = model
            .text()
            .offset_to_point(model.primary_selection().head());
        (point.row, point.column)
    });
    assert_eq!(cursor, (1, 2));
}

#[path = "vim_pick_tests.rs"]
mod pick_tests;

#[path = "vim_filter_tests.rs"]
mod vim_filter_tests;

/// A map that stops at a command says why, in one sentence for a quit and
/// another for a command that finishes later.
#[gpui::test]
fn a_stopped_map_says_why(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, &["a.txt", "b.txt"]);
    let (workbench, mut vcx) = window(cx, root, &["a.txt", "b.txt"]);
    let cx = &mut vcx;
    for (to, said) in [
        (":e a.txt<CR>dd", "a command that finishes later"),
        (":q<CR>dd", "a quit"),
    ] {
        let editor = active(&workbench, cx);
        let map = Remap {
            modes: vec![RemapMode::Normal],
            from: "X".into(),
            to: to.into(),
            recursive: false,
        };
        cx.update(|_, cx| set_vim_remaps(cx, &[map], ","));
        draw(cx);
        cx.simulate_keystrokes("shift-x");
        draw(cx);
        let message = editor.read_with(cx, |editor, _| {
            editor.vim_state()?.message().map(str::to_owned)
        });
        assert_eq!(
            message,
            Some(format!("a map's keys after {said} aren't run")),
            "{to}"
        );
    }
}
