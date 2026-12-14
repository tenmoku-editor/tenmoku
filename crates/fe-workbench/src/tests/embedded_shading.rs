//! Embedded languages shaded in a real workbench: off by default, and, on,
//! a fragment's rows as one block that follows edits.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_editor::decorations::{Decoration, DecorationKind, Tint};
use fe_gpui::EditorView;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use tempfile::TempDir;

use crate::{Launch, Workbench};

/// Draws until nothing changes: an injected language compiles in the
/// background, and the marks a draw sets ask for another.
pub(super) fn settle(cx: &mut VisualTestContext) {
    for _ in 0..6 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
}

pub(super) fn workbench(
    cx: &mut TestAppContext,
    on: bool,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = super::open(cx, launch);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    workbench.update(cx, |workbench, _| workbench.embedded_shading.on = on);
    (workbench, cx)
}

pub(super) fn write(dir: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

pub(super) fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    settle(cx);
    workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the file is shown")
}

/// Every decoration `editor`'s model hands its painter, from any provider.
fn drawn(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Decoration> {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        model.decorations(0..model.text().len())
    })
}

/// The embedded marks, each its kind and its text.
pub(super) fn marks(
    workbench: &Entity<Workbench>,
    editor: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> Vec<(DecorationKind, String)> {
    let found = workbench.read_with(cx, |workbench, cx| {
        workbench.embedded_decorations(editor, cx)
    });
    editor.read_with(cx, |view, _| {
        let text = view.model().text().to_string();
        (found.into_iter())
            .map(|mark| {
                assert_eq!(mark.tint, Tint::Embedded);
                (mark.kind, text[mark.range].to_owned())
            })
            .collect()
    })
}

const MARKDOWN: &str = "# Request\n\nA body:\n\n```json\n{\n  \"a\": 1\n}\n```\n";

const HTML: &str = "<p>x</p><style>p { color: red }</style>\n\
                    <script>let a;\nlet b;\nlet c;</script>\n";

#[gpui::test]
fn embedded_shading_off_by_default(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, false);
    // Off unless the setting turns it on.
    assert!(!workbench.read_with(cx, |workbench, _| {
        crate::embedded_shading::embedded_shading_enabled(workbench)
    }));
    for (name, text) in [("request.md", MARKDOWN), ("page.html", HTML)] {
        let editor = open(&workbench, &write(&dir, name, text), cx);
        assert_eq!(marks(&workbench, &editor, cx), []);
        assert!(
            drawn(&editor, cx)
                .iter()
                .all(|it| it.tint != Tint::Embedded),
            "{name}"
        );
    }
    // No editor got a provider, and no draw is followed by a sync.
    workbench.read_with(cx, |workbench, _| {
        assert_eq!(workbench.embedded_shading.slot_count(), 0);
        assert!(!workbench.embedded_shading.needs_sync());
    });
}

#[gpui::test]
fn a_fragment_s_rows_read_as_one_block(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, true);

    // A JSON body, as an .http request's: every row of it whole, one band
    // across the editor through each row's end.
    let editor = open(&workbench, &write(&dir, "request.md", MARKDOWN), cx);
    assert_eq!(
        marks(&workbench, &editor, cx),
        [(
            DecorationKind::RowBackground,
            "{\n  \"a\": 1\n}\n".to_owned()
        )]
    );
    // They reach the editor's painter, under everything else.
    let painted: Vec<_> = (drawn(&editor, cx).into_iter())
        .filter(|it| it.tint == Tint::Embedded)
        .collect();
    assert_eq!(painted.len(), 1);
    assert!(painted[0].priority < 0);

    // A <style> on a row of its own text: behind the CSS alone. A <script>
    // over three rows: behind its text on the first and last, and a band
    // across the row between.
    let editor = open(&workbench, &write(&dir, "page.html", HTML), cx);
    assert_eq!(
        marks(&workbench, &editor, cx),
        [
            (DecorationKind::Highlight, "p { color: red }".to_owned()),
            (DecorationKind::Highlight, "let a;".to_owned()),
            (DecorationKind::RowBackground, "let b;\n".to_owned()),
            (DecorationKind::Highlight, "let c;".to_owned()),
        ]
    );
}

#[gpui::test]
fn embedded_marks_follow_edits_and_clear_with_the_layer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, true);
    let editor = open(&workbench, &write(&dir, "request.md", MARKDOWN), cx);
    let body = "{\n  \"a\": 1\n}\n".to_owned();
    let start = MARKDOWN.find(&body).unwrap();
    let ranges = |cx: &mut VisualTestContext| {
        let found = workbench.read_with(cx, |workbench, cx| {
            workbench.embedded_decorations(&editor, cx)
        });
        found.into_iter().map(|it| it.range).collect::<Vec<_>>()
    };
    assert_eq!(ranges(cx), vec![start..start + body.len()]);

    // Text above it: the marks move with it, before any draw.
    editor.update(cx, |view, cx| {
        view.model_mut().select_range(0..0, false);
        view.model_mut().insert("Intro.\n");
        cx.notify();
    });
    let moved = start + "Intro.\n".len();
    assert_eq!(ranges(cx), vec![moved..moved + body.len()]);
    settle(cx);
    assert_eq!(ranges(cx), vec![moved..moved + body.len()]);
    assert_eq!(
        marks(&workbench, &editor, cx),
        [(DecorationKind::RowBackground, body)]
    );

    // The fence gone, so its layer: so are the marks.
    editor.update(cx, |view, cx| {
        let text = view.model().text().to_string();
        let fence = text.find("```json").unwrap();
        view.model_mut().select_range(fence..fence + 3, false);
        view.model_mut().insert("~~");
        cx.notify();
    });
    settle(cx);
    assert_eq!(marks(&workbench, &editor, cx), []);
    assert!(
        drawn(&editor, cx)
            .iter()
            .all(|it| it.tint != Tint::Embedded)
    );
}

#[gpui::test]
fn turning_it_off_takes_every_mark_away_a_split_s_too(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, true);
    let editor = open(&workbench, &write(&dir, "request.md", MARKDOWN), cx);
    assert_eq!(marks(&workbench, &editor, cx).len(), 1);
    // A split, with no draw between it and shading going off: it holds a
    // copy of its original's provider.
    workbench.update_in(cx, |workbench, window, cx| {
        let new = (workbench.workspace().clone()).update(cx, |workspace, cx| {
            workspace.split(crate::pane_group::Direction::Right, window, cx)
        });
        workbench.activate(new, window, cx);
    });
    let copy = workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the split shows it");
    assert!(drawn(&copy, cx).iter().any(|it| it.tint == Tint::Embedded));

    workbench.update(cx, |workbench, cx| {
        workbench.embedded_shading.on = false;
        cx.notify();
    });
    settle(cx);
    for shown in [&editor, &copy] {
        assert!(drawn(shown, cx).iter().all(|it| it.tint != Tint::Embedded));
        assert_eq!(marks(&workbench, shown, cx), []);
    }
    workbench.read_with(cx, |workbench, _| {
        assert_eq!(workbench.embedded_shading.slot_count(), 0);
        assert!(!workbench.embedded_shading.needs_sync(), "nothing runs now");
    });

    // Back on: one provider each, its marks once.
    workbench.update(cx, |workbench, cx| {
        workbench.embedded_shading.on = true;
        cx.notify();
    });
    settle(cx);
    let painted = drawn(&copy, cx);
    assert_eq!(
        painted
            .iter()
            .filter(|it| it.tint == Tint::Embedded)
            .count(),
        1
    );
}

#[gpui::test]
fn an_edit_with_the_islands_not_found_takes_the_old_marks_away(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, true);
    let editor = open(&workbench, &write(&dir, "request.md", MARKDOWN), cx);
    let body = "{\n  \"a\": 1\n}\n";
    assert_eq!(
        marks(&workbench, &editor, cx),
        [(DecorationKind::RowBackground, body.to_owned())]
    );

    // Found short, at the same text: the marks are of it, and stay.
    workbench.update(cx, |workbench, cx| {
        workbench.embedded_shading.incomplete = true;
        cx.notify();
    });
    settle(cx);
    assert_eq!(marks(&workbench, &editor, cx).len(), 1);

    // Text inside the marked bytes, then found short: the old marks would
    // stretch over it, so they go till the islands are found.
    editor.update(cx, |view, cx| {
        let at = view.model().text().to_string().find("  \"a\"").unwrap();
        view.model_mut().select_range(at..at, false);
        view.model_mut().insert("not json\n");
        cx.notify();
    });
    settle(cx);
    assert_eq!(marks(&workbench, &editor, cx), []);
    assert!(
        drawn(&editor, cx)
            .iter()
            .all(|it| it.tint != Tint::Embedded)
    );

    // Found whole again: back.
    workbench.update(cx, |workbench, cx| {
        workbench.embedded_shading.incomplete = false;
        cx.notify();
    });
    settle(cx);
    assert_eq!(
        marks(&workbench, &editor, cx),
        [(
            DecorationKind::RowBackground,
            "{\nnot json\n  \"a\": 1\n}\n".to_owned()
        )]
    );
}

#[path = "embedded_shading_islands2.rs"]
pub(super) mod islands2;
