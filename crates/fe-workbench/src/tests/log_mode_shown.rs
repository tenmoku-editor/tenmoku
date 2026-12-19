//! Log mode's colours on what a frame shows past a long row's first 64 KiB
//! and past a large fold, and on a diff whose sides have no path.

use std::path::PathBuf;

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_gpui::{DiffSide, DiffView, EditorView};
use gpui::{AppContext as _, Entity, Hsla, TestAppContext, VisualTestContext};

use super::reassigned_underline::{open, settle, workbench, write};

const STAMP: &str = "2026-12-18T10:00:00Z";

/// The colour byte `offset` of `editor` was drawn in, and the theme's plain
/// text's.
fn drawn(editor: &Entity<EditorView>, offset: usize, cx: &mut VisualTestContext) -> (Hsla, Hsla) {
    editor.read_with(cx, |view, _| {
        let color = view.drawn_color(offset).expect("the offset is shown");
        (color, view.theme().foreground)
    })
}

#[gpui::test]
fn a_long_row_scrolled_past_64_kib_keeps_its_log_colours(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let text = format!("{STAMP} ERROR {}", "word ".repeat(30_000));
    let path = write(&dir, "server.log", &text);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    editor.update(cx, |view, cx| {
        view.model_mut().set_soft_wrap(false);
        cx.notify();
    });
    settle(cx);
    let (error, plain) = drawn(&editor, STAMP.len() + 1, cx);
    assert_ne!(error, plain);

    // The caret to the row's end brings it into view.
    cx.simulate_keystrokes("cmd-right");
    settle(cx);
    let near_end = text.len() - 10;
    assert!(near_end > 64 * 1024);
    assert_eq!(drawn(&editor, near_end, cx).0, error);
}

#[gpui::test]
fn rows_after_a_large_fold_keep_their_level_colour(cx: &mut TestAppContext) {
    // More hidden than log mode styles in one call.
    const HIDDEN: u32 = 2_000;
    let dir = tempfile::tempdir().unwrap();
    let text = format!("{STAMP} ERROR failed\n").repeat(HIDDEN as usize + 5);
    let path = write(&dir, "server.log", &text);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    editor.update(cx, |view, cx| {
        view.model_mut().fold_rows(0..=HIDDEN);
        cx.notify();
    });
    settle(cx);
    let row = text.len() / (HIDDEN as usize + 5);
    let level = STAMP.len() + 1;
    let (error, plain) = drawn(&editor, level, cx);
    assert_ne!(error, plain);
    for after in HIDDEN as usize + 1..HIDDEN as usize + 5 {
        assert_eq!(drawn(&editor, after * row + level, cx).0, error, "{after}");
    }
}

/// A revision comparison: neither side's model has a path, only the view.
#[gpui::test]
fn a_diff_of_two_revisions_enters_log_mode_by_its_tabs_name(cx: &mut TestAppContext) {
    let (workbench, cx) = workbench(cx);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let diff = cx.update(|_, cx| {
        let side = |title: &str, text: &str| {
            DiffSide::new(title.to_owned(), EditorModel::new(Buffer::new(text), None)).read_only()
        };
        let diff = cx.new(|cx| {
            // Nothing a log by content would need.
            let left = side("old", "warning: disk at 91%\n");
            let right = side("new", "warning: disk at 92%\n");
            DiffView::new("server.log", left, right, cx)
                .with_compared_path(PathBuf::from("server.log"))
        });
        pane.update(cx, |pane, cx| pane.add_item(Box::new(diff.clone()), cx));
        diff
    });
    settle(cx);
    let sides = diff.read_with(cx, |diff, _| [diff.left().clone(), diff.right().clone()]);
    for side in &sides {
        let (color, plain) = drawn(side, 0, cx);
        assert_ne!(color, plain);
    }
}
