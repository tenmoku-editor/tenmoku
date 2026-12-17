//! `editor.diff_mode`: the mode a new [`DiffView`] opens in.

use fe_buffer::Buffer;
use fe_config::{DiffMode, EditorSettings};
use gpui::TestAppContext;

use super::*;
use crate::{EditorTheme, init, set_restore_style};

fn open(cx: &mut TestAppContext) -> Entity<DiffView> {
    cx.new(|cx| {
        let left = EditorModel::new(Buffer::new("fn f() {}\n"), None);
        let right = EditorModel::new(Buffer::new("fn g() {}\n"), None);
        let left = DiffSide::new("Index", left).read_only();
        DiffView::new("a.rs", left, DiffSide::new("Working Tree", right), cx)
    })
}

fn set_mode(mode: DiffMode, cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings = EditorSettings {
            diff_mode: mode,
            ..Default::default()
        };
        let theme = EditorTheme::default_dark(cx);
        set_restore_style(cx, theme, settings);
    });
}

#[gpui::test]
fn new_views_open_in_the_set_mode(cx: &mut TestAppContext) {
    cx.update(init);
    let lines = open(cx);
    assert!(!lines.read_with(cx, |diff, _| diff.is_syntax()));

    set_mode(DiffMode::Syntax, cx);
    let first = open(cx);
    let second = open(cx);
    cx.run_until_parked();
    assert!(first.read_with(cx, |diff, _| diff.is_syntax()));
    assert!(second.read_with(cx, |diff, _| diff.is_syntax()));
    // It's the syntax diff that lands, not only the switch that's set.
    assert!(first.read_with(cx, |diff, _| diff.syntax.landed > 0));
    // A view already open keeps its mode.
    assert!(!lines.read_with(cx, |diff, _| diff.is_syntax()));

    first.update(cx, |diff, cx| diff.toggle_syntax(cx));
    assert!(!first.read_with(cx, |diff, _| diff.is_syntax()));
    assert!(second.read_with(cx, |diff, _| diff.is_syntax()));
    let mode = cx.update(|cx| crate::pane_item::restore_style(cx).1.diff_mode);
    assert_eq!(mode, DiffMode::Syntax);
    assert!(open(cx).read_with(cx, |diff, _| diff.is_syntax()));
}
