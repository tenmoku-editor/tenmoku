//! A workspace edit's text edits to a closed file outside the project
//! root: refused when pushed, applied when the user asked for them.

use std::fs;

use fe_lsp::{FileEdits, PositionEncoding};
use gpui::TestAppContext;
use lsp_types::{Position, Range, TextEdit};

use crate::tests::lsp::Lsp;

/// An edit of `out.txt` in a folder of its own, replacing "a" with "b".
fn outside() -> (tempfile::TempDir, Vec<FileEdits>) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("out.txt");
    fs::write(&path, "a\n").unwrap();
    let edit = TextEdit {
        range: Range {
            start: Position::new(0, 0),
            end: Position::new(0, 1),
        },
        new_text: "b".into(),
    };
    let edits = vec![FileEdits::closed(path, vec![edit], PositionEncoding::Utf8)];
    (folder, edits)
}

#[gpui::test]
fn a_pushed_edit_to_a_closed_file_outside_the_root_is_refused(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let (folder, edits) = outside();
    let workbench = s.workbench.clone();
    let result = workbench.update(&mut s.cx, |w, cx| w.apply_file_edits(edits, cx));
    assert!(result.is_err());
    assert_eq!(
        fs::read_to_string(folder.path().join("out.txt")).unwrap(),
        "a\n"
    );
}

#[gpui::test]
fn a_user_edit_to_a_closed_file_outside_the_root_applies(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    let (folder, edits) = outside();
    let workbench = s.workbench.clone();
    let result = workbench.update(&mut s.cx, |w, cx| w.apply_user_file_edits(edits, cx));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        fs::read_to_string(folder.path().join("out.txt")).unwrap(),
        "b\n"
    );
}
