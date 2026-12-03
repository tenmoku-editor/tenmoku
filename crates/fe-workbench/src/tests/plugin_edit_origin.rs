//! A plugin code action's edit is one undo step under the plugin's origin
//! (`Origin::Host(plugin id)`), applied directly or accepted from its
//! preview; a language server's edit stays the user's, and plugin-scoped
//! undo finds the plugin's.

use std::{cell::Cell, fs, sync::Arc};

use fe_buffer::{Buffer, Origin};
use fe_lsp::FileEdits;
use gpui::{Entity, TestAppContext};

use crate::{Workbench, tests::lsp::Lsp, workspace_edit::refactor_preview::RefactorPreview};

const PLUGIN: &str = "acme.words";
const FILE: &str = "src/lib.rs";
const TEXT: &str = "pub fn f() {}\n";

/// `src/lib.rs` open, and a `FileEdits` of it renaming `f` to `go`.
fn setup(cx: &mut TestAppContext) -> (Lsp, FileEdits) {
    let mut s = Lsp::new(cx);
    fs::write(s.path(FILE), TEXT).unwrap();
    s.open(FILE);
    let (buffer, version) = s.workbench.read_with(&s.cx, |w, cx| {
        let buffer = w
            .active_editor(cx)
            .expect("shown")
            .read(cx)
            .model()
            .buffer();
        (buffer.id(), buffer.version())
    });
    let edits = FileEdits::open(s.path(FILE), buffer, version, vec![(7..8, "go".into())]);
    (s, edits)
}

fn text(s: &Lsp) -> String {
    s.workbench.read_with(&s.cx, |w, cx| {
        let editor: &Entity<_> = w.active_editor(cx).expect("shown");
        editor.read(cx).model().buffer().text().to_string()
    })
}

/// Undoes the latest step made by an origin `matching` says, and whether
/// there was one.
fn undo(s: &mut Lsp, matching: impl Fn(&Origin) -> bool) -> bool {
    let editor = s
        .workbench
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("shown");
    editor.update(&mut s.cx, |editor, _| {
        let mut buffer = editor.model_mut().buffer_mut();
        buffer.undo(matching).unwrap().is_some()
    })
}

fn apply(s: &mut Lsp, edits: Vec<FileEdits>) {
    s.workbench
        .update(&mut s.cx, |w: &mut Workbench, cx| {
            w.apply_user_file_edits(edits, cx)
        })
        .expect("applied");
}

#[gpui::test]
fn a_plugin_action_edit_is_one_undo_step_under_the_plugin(cx: &mut TestAppContext) {
    let (mut s, edits) = setup(cx);
    apply(&mut s, vec![edits.by_plugin(PLUGIN)]);
    assert_eq!(text(&s), "pub fn go() {}\n");

    // Not the user's: undo of the user's origin finds nothing.
    assert!(!undo(&mut s, |origin| *origin == Origin::User));
    assert_eq!(text(&s), "pub fn go() {}\n");

    // Plugin-scoped undo takes the whole edit back, in one step.
    let host = Origin::Host(PLUGIN.into());
    assert!(undo(&mut s, |origin| *origin == host));
    assert_eq!(text(&s), TEXT);
    assert!(!undo(&mut s, |origin| *origin == host));
}

#[gpui::test]
fn a_server_action_edit_stays_the_users(cx: &mut TestAppContext) {
    let (mut s, edits) = setup(cx);
    apply(&mut s, vec![edits]);
    assert_eq!(text(&s), "pub fn go() {}\n");
    let host = Origin::Host(PLUGIN.into());
    assert!(!undo(&mut s, |origin| *origin == host));
    assert!(undo(&mut s, |origin| *origin == Origin::User));
    assert_eq!(text(&s), TEXT);
}

#[gpui::test]
fn an_accepted_preview_keeps_the_plugin_origin(cx: &mut TestAppContext) {
    let (mut s, edits) = setup(cx);
    let edits = edits.by_plugin(PLUGIN);
    // A second buffer's id: the action edits beyond its source, so it's previewed.
    let other = Buffer::new("").id();
    assert!(RefactorPreview::needs_preview(
        std::slice::from_ref(&edits),
        other
    ));
    let asked = Cell::new(0);
    let mut preview = RefactorPreview::new("Fix", vec![edits], |_, _| {
        asked.set(asked.get() + 1);
        Ok(TEXT.to_owned())
    })
    .expect("previewed");
    // What accepting applies is the plugin's.
    let selected = preview.selected();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].plugin, Some(Arc::from(PLUGIN)));
    apply(&mut s, selected);
    let host = Origin::Host(PLUGIN.into());
    assert!(undo(&mut s, |origin| *origin == host));
    assert_eq!(text(&s), TEXT);
}
