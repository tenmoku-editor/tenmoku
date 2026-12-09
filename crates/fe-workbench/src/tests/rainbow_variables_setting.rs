//! `editor.rainbow_variables` toggled in a running workbench adds and
//! removes the rainbow marks of an open file with no restart.

use std::sync::Arc;

use fe_config::{Settings, SettingsEvent};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::Workbench;
use crate::rainbow_variables::tests::{
    TYPESCRIPT, named, open, rainbow, settle, want_in_order, workbench, write,
};

/// Reloads settings whose `editor.rainbow_variables` goes `from` to `to`.
fn reload(workbench: &Entity<Workbench>, from: bool, to: bool, cx: &mut VisualTestContext) {
    let mut before = Settings::default();
    before.editor.rainbow_variables = from;
    let mut after = Settings::default();
    after.editor.rainbow_variables = to;
    let event = SettingsEvent {
        settings: Arc::new(after),
        previous: Arc::new(before),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    settle(cx);
}

#[gpui::test]
fn toggling_the_setting_adds_and_removes_the_marks(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.ts", TYPESCRIPT);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert_eq!(rainbow(&editor, false, cx), []);

    reload(&workbench, false, true, cx);
    assert_eq!(named(&rainbow(&editor, false, cx)), want_in_order());

    reload(&workbench, true, false, cx);
    assert_eq!(rainbow(&editor, false, cx), []);
}
