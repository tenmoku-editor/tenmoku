//! The Undo Tree panel (`undo_tree_panel.rs`): its show, toggle and
//! `:Undotree…` commands, its rows and their lanes, and following the
//! active editor.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use fe_buffer::{Buffer, Origin, UndoTree};
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_git::graph::{GraphLine, GraphRow};
use fe_gpui::{EditorSettings, EditorTheme, EditorView, commands::RunCommand, set_vim_enabled};
use fe_test_support::draw;
use fe_ui::RowsOwner as _;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{Row, UndoTreePanel, graph_rows};
use crate::{DockPanel, Launch, Workbench, workbench_commands::local_history_view::stamp};

const TEXT: &str = "one\n";

/// A window on `root` holding `a.txt` and `b.txt`, with `a.txt` open and
/// focused.
pub(super) fn window(
    cx: &mut TestAppContext,
    root: &Path,
) -> (Entity<Workbench>, VisualTestContext) {
    for name in ["a.txt", "b.txt"] {
        std::fs::write(root.join(name), TEXT).unwrap();
    }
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
    open(&workbench, &root.join("a.txt"), cx);
    (workbench, vcx)
}

/// Opens `path` in the active pane, or shows its tab.
fn open(workbench: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
}

/// Runs the typed command `id`.
pub(super) fn run(id: &str, cx: &mut VisualTestContext) {
    let run = RunCommand(
        Invocation::of(id)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// Types `:{line}` and Enter in the focused editor.
fn ex(line: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(":");
    cx.simulate_input(line);
    cx.simulate_keystrokes("enter");
    draw(cx);
}

pub(super) fn editor(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    (workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned()))
        .expect("an editor is shown")
}

pub(super) fn panel(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Entity<UndoTreePanel> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.dock().read(cx).undo_tree().cloned()).expect("the panel was made")
    })
}

/// Whether the panel shows, and whether it has focus.
pub(super) fn shown(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (bool, bool) {
    let visible = workbench.read_with(cx, |workbench, cx| {
        workbench.tool_shown(DockPanel::UndoTree.id(), cx)
    });
    let panel = panel(workbench, cx);
    let focused = cx.update(|window, cx| panel.focus_handle(cx).contains_focused(window, cx));
    (visible, focused)
}

pub(super) fn editor_focused(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    let editor = editor(workbench, cx);
    cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx))
}

pub(super) fn focus_editor(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let editor = editor(workbench, cx);
    focus(&editor, cx);
}

fn focus(editor: &Entity<EditorView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
}

fn focused(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx))
}

/// `editor`'s vim message, emptied.
fn message(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| {
        editor.update(cx, |editor, cx| {
            let message = editor.vim_state()?.message().map(str::to_owned);
            editor.set_vim_message("", cx);
            message.filter(|message| !message.is_empty())
        })
    })
}

/// Does `change` to the active editor's buffer, without telling anything
/// to draw: the next frame shows it.
pub(super) fn change(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
    change: impl FnOnce(&mut Buffer),
) {
    let editor = editor(workbench, cx);
    cx.update(|_, cx| {
        editor.update(cx, |editor, _| change(&mut editor.model_mut().buffer_mut()));
    });
}

pub(super) fn edit(buffer: &mut Buffer, at: usize, text: &str) {
    buffer.edit([(at..at, text)], Origin::User).unwrap();
}

pub(super) fn undo(buffer: &mut Buffer) {
    buffer.undo(|origin| *origin == Origin::User).unwrap();
}

/// Each row's change number, and whether it's saved and current.
pub(super) fn marks(
    panel: &Entity<UndoTreePanel>,
    cx: &mut VisualTestContext,
) -> Vec<(u64, bool, bool)> {
    panel.read_with(cx, |panel, _| {
        (panel.rows().iter())
            .map(|row| (row.seq, row.saved, row.current))
            .collect()
    })
}

fn line(from: usize, to: usize, color: usize) -> GraphLine {
    GraphLine { from, to, color }
}

fn row(column: usize, color: usize, top: &[GraphLine], bottom: &[GraphLine]) -> GraphRow {
    GraphRow {
        column,
        color,
        top: top.to_vec(),
        bottom: bottom.to_vec(),
    }
}

/// The user's tree after `steps` on an empty buffer: a number edits, a 0
/// undoes.
fn tree(steps: &[u32]) -> UndoTree {
    let mut buffer = Buffer::new("");
    for &step in steps {
        match step {
            0 => undo(&mut buffer),
            _ => edit(&mut buffer, 0, &step.to_string()),
        }
    }
    buffer.undo_tree(&Origin::User)
}

#[test]
fn graph_rows_single_line() {
    let tree = tree(&[1, 2, 3]);
    let straight = line(0, 0, 0);
    assert_eq!(
        graph_rows(&tree),
        [
            row(0, 0, &[], &[straight]),
            row(0, 0, &[straight], &[straight]),
            row(0, 0, &[straight], &[straight]),
            // Original ends the lane.
            row(0, 0, &[straight], &[]),
        ]
    );
}

#[test]
fn graph_rows_two_branches() {
    // 1, then 2; undone to 1, then 3: 2 and 3 both from 1.
    let tree = tree(&[1, 2, 0, 3]);
    assert_eq!(tree.node(3).unwrap().parent, 1);
    let (first, second) = (line(0, 0, 0), line(1, 1, 1));
    assert_eq!(
        graph_rows(&tree),
        [
            // 3, the newest, in the first lane.
            row(0, 0, &[], &[first]),
            // 2, the older branch, opens the second.
            row(1, 1, &[first], &[first, second]),
            // 1, where they fork, joins them.
            row(0, 0, &[first, line(1, 0, 1)], &[first]),
            row(0, 0, &[first], &[]),
        ]
    );
}

#[test]
fn graph_rows_nested_forks() {
    // 1, 2, 3; undone to 2, then 4; undone to 1, then 5: 3 and 4 fork from
    // 2, and 2 and 5 from 1.
    let tree = tree(&[1, 2, 3, 0, 4, 0, 0, 5]);
    let parents: Vec<u64> = tree.nodes.iter().map(|node| node.parent).collect();
    assert_eq!(parents, [0, 1, 2, 2, 1]);
    let (a, b, c) = (line(0, 0, 0), line(1, 1, 1), line(2, 2, 2));
    assert_eq!(
        graph_rows(&tree),
        [
            row(0, 0, &[], &[a]),
            row(1, 1, &[a], &[a, b]),
            row(2, 2, &[a, b], &[a, b, c]),
            // 2 joins 3's lane into 4's.
            row(1, 1, &[a, b, line(2, 1, 2)], &[a, b]),
            // 1 joins 2's into 5's.
            row(0, 0, &[a, line(1, 0, 1)], &[a]),
            row(0, 0, &[a], &[]),
        ]
    );
}

#[gpui::test]
fn toggle_shows_and_hides(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    run("undo_tree.toggle", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    run("undo_tree.toggle", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));
    // And again, the panel made.
    run("undo_tree.toggle", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    run("undo_tree.toggle", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));
}

#[gpui::test]
fn vim_undotree_commands(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    cx.update(|_, cx| set_vim_enabled(cx, true));
    draw(cx);

    ex("UndotreeShow", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    focus_editor(&workbench, cx);
    ex("UndotreeHide", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));

    ex("UndotreeToggle", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    focus_editor(&workbench, cx);
    ex("UndotreeToggle", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));

    ex("UndotreeFocus", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    focus_editor(&workbench, cx);
    // Hidden, hiding again leaves the editor focused.
    ex("UndotreeHide", cx);
    ex("UndotreeHide", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));

    let editor = editor(&workbench, cx);
    message(&editor, cx);
    for line in [
        "UndotreeFoo",
        "Undotree",
        "UndotreeShow!",
        "UndotreeShow now",
    ] {
        ex(line, cx);
        let answer = format!("E492: Not an editor command: {line}");
        assert_eq!(message(&editor, cx), Some(answer), ":{line}");
        assert_eq!(shown(&workbench, cx), (false, false), ":{line}");
    }
}

#[gpui::test]
fn rows_show_the_tree(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let now = SystemTime::now();
    let ms = |ago: Duration| (now - ago).duration_since(SystemTime::UNIX_EPOCH).unwrap();
    let ms = |ago| u64::try_from(ms(ago).as_millis()).unwrap();
    let clock = Arc::new(AtomicU64::new(0));
    let (day, hour, minute) = (24 * 3600, 3600, 60);
    change(&workbench, cx, |buffer| {
        let read = clock.clone();
        buffer.set_clock(move || read.load(Ordering::SeqCst));
        clock.store(ms(Duration::from_secs(2 * day)), Ordering::SeqCst);
        edit(buffer, 0, "x");
        clock.store(ms(Duration::from_secs(5 * minute)), Ordering::SeqCst);
        buffer.edit([(0..1, "yz")], Origin::User).unwrap();
        buffer.did_save();
        undo(buffer);
        clock.store(ms(Duration::from_secs(2 * hour)), Ordering::SeqCst);
        edit(buffer, 1, "abc");
    });
    run("undo_tree.show", cx);
    let panel = panel(&workbench, cx);
    let at = |ago: u64| {
        Some(SystemTime::UNIX_EPOCH + Duration::from_millis(ms(Duration::from_secs(ago))))
    };
    let rows = [
        Row {
            seq: 3,
            at: at(2 * hour),
            inserted: 3,
            removed: 0,
            saved: false,
            current: true,
        },
        Row {
            seq: 2,
            at: at(5 * minute),
            inserted: 2,
            removed: 1,
            saved: true,
            current: false,
        },
        Row {
            seq: 1,
            at: at(2 * day),
            inserted: 1,
            removed: 0,
            saved: false,
            current: false,
        },
        Row {
            seq: 0,
            at: None,
            inserted: 0,
            removed: 0,
            saved: false,
            current: false,
        },
    ];
    panel.read_with(cx, |panel, _| assert_eq!(panel.rows(), rows));
    let then = stamp(at(2 * day).unwrap());
    let texts: Vec<_> = (rows.iter())
        .map(|row| {
            let (time, size) = (row.time(SystemTime::now()), row.size());
            (
                row.number().to_string(),
                time.map(String::from),
                size.map(String::from),
            )
        })
        .collect();
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        texts,
        [
            ("3".into(), some("2 hours ago"), some("+3 −0")),
            ("2".into(), some("5 minutes ago"), some("+2 −1")),
            ("1".into(), Some(then.clone()), some("+1 −0")),
            ("Original".into(), None, None),
        ]
    );
    let names: Vec<String> = cx.update(|_, cx| {
        (0..4)
            .map(|ix| panel.read(cx).list_row_name(ix, cx).to_string())
            .collect()
    });
    assert_eq!(
        names,
        [
            "Change 3, 2 hours ago, 3 bytes added, 0 removed, current".to_owned(),
            "Change 2, 5 minutes ago, 2 bytes added, 1 removed, saved".to_owned(),
            format!("Change 1, {then}, 1 byte added, 0 removed"),
            "Original".to_owned(),
        ]
    );
    // The graph: 3 and 2 fork from 1.
    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.graph().len(), 4);
        assert_eq!(panel.graph()[1].column, 1);
    });
}

#[gpui::test]
fn follows_the_focused_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (workbench, mut vcx) = window(cx, root);
    let cx = &mut vcx;
    run("undo_tree.show", cx);
    let panel = panel(&workbench, cx);
    assert_eq!(marks(&panel, cx), [(0, false, true)]);

    // An edit shows on the next frame.
    change(&workbench, cx, |buffer| edit(buffer, 0, "x"));
    draw(cx);
    assert_eq!(marks(&panel, cx), [(1, false, true), (0, false, false)]);
    // An undo, back to the text as saved.
    change(&workbench, cx, undo);
    draw(cx);
    assert_eq!(marks(&panel, cx), [(1, false, false), (0, false, true)]);
    // A save of that clean state, which changes neither the history's
    // revision, nor whether it's dirty, nor the disk stamp.
    change(&workbench, cx, Buffer::did_save);
    draw(cx);
    assert_eq!(marks(&panel, cx), [(1, false, false), (0, true, true)]);
    // A save of an edit.
    change(&workbench, cx, |buffer| edit(buffer, 0, "y"));
    draw(cx);
    change(&workbench, cx, Buffer::did_save);
    draw(cx);
    let saved = [(2, true, true), (1, false, false), (0, true, false)];
    assert_eq!(marks(&panel, cx), saved);

    // Another tab shows its own buffer's tree.
    open(&workbench, &root.join("b.txt"), cx);
    assert_eq!(marks(&panel, cx), [(0, false, true)]);
    open(&workbench, &root.join("a.txt"), cx);
    assert_eq!(marks(&panel, cx), saved);

    // A tab that isn't a text editor shows the empty state.
    std::fs::write(root.join("logo.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    open(&workbench, &root.join("logo.png"), cx);
    panel.read_with(cx, |panel, _| {
        assert!(panel.is_empty_state());
        assert!(panel.rows().is_empty());
    });
    open(&workbench, &root.join("a.txt"), cx);
    panel.read_with(cx, |panel, _| assert!(!panel.is_empty_state()));
    assert_eq!(marks(&panel, cx), saved);
}

#[gpui::test]
fn vim_undotree_commands_from_a_diff_side_and_the_commit_box(cx: &mut TestAppContext) {
    use crate::workbench::git_diff::git_diff_tests::{fixture, open_head_diff, window};
    let dir = fixture();
    let (workbench, mut vcx) = window(cx, dir.path(), None);
    let cx = &mut vcx;
    open_head_diff(&workbench, "a.rs", cx);
    // A side of the diff, not a tab's editor.
    let side = editor(&workbench, cx);
    let tabs = workbench.read_with(cx, |workbench, cx| workbench.open_editors(cx));
    assert!(!tabs.contains(&side));

    focus(&side, cx);
    ex("UndotreeShow", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    focus(&side, cx);
    ex("UndotreeHide", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(focused(&side, cx));
    ex("UndotreeToggle", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    // Hidden from the panel, focus goes back to the diff's side.
    run("undo_tree.toggle", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(focused(&side, cx));

    run("git.show_changes", cx);
    let commit_box = workbench.read_with(cx, |workbench, cx| {
        let changes = workbench.dock().read(cx).changes().clone();
        changes.read(cx).commit_box().cloned()
    });
    let commit_box = commit_box.expect("the Changes panel has its box");
    // The box takes focus in insert mode.
    focus(&commit_box, cx);
    cx.simulate_keystrokes("escape");
    ex("UndotreeFocus", cx);
    assert_eq!(shown(&workbench, cx), (true, true));
    // Any other word is the box's to answer.
    run("git.show_changes", cx);
    focus(&commit_box, cx);
    cx.simulate_keystrokes("escape");
    message(&commit_box, cx);
    ex("UndotreeFoo", cx);
    let answer = "E492: Not an editor command: UndotreeFoo".to_owned();
    assert_eq!(message(&commit_box, cx), Some(answer));
    assert!(!shown(&workbench, cx).0);
}
