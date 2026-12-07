//! `editor.underline_reassigned`: the underlines follow a reload.

use std::sync::Arc;

use fe_config::{Settings, SettingsEvent};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::reassigned_underline::{names, open, settle, workbench, write};
use crate::Workbench;

/// Reloads settings whose `editor.underline_reassigned` goes `from` to `to`.
fn reload(workbench: &Entity<Workbench>, from: bool, to: bool, cx: &mut VisualTestContext) {
    let mut before = Settings::default();
    before.editor.underline_reassigned = from;
    let mut after = Settings::default();
    after.editor.underline_reassigned = to;
    let event = SettingsEvent {
        settings: Arc::new(after),
        previous: Arc::new(before),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    settle(cx);
}

#[gpui::test]
fn turning_the_setting_off_clears_the_underlines_and_on_brings_them_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let first = write(&dir, "a.ts", "let count = 0;\ncount += 1;\n");
    let second = write(&dir, "b.ts", "let total = 0;\ntotal += 1;\n");
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &first, cx);
    assert_eq!(names(&editor, cx), ["count", "count"]);

    reload(&workbench, true, false, cx);
    assert_eq!(names(&editor, cx), Vec::<String>::new());

    // A file opened while off gets none either.
    let later = open(&workbench, &second, cx);
    assert_eq!(names(&later, cx), Vec::<String>::new());

    reload(&workbench, false, true, cx);
    assert_eq!(names(&editor, cx), ["count", "count"]);
    assert_eq!(names(&later, cx), ["total", "total"]);
}
