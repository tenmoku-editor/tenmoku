//! A [`DiffView`]'s host hooks: a toolbar view above the side headers, and
//! side titles a host can change.

use fe_buffer::Buffer;
use fe_test_support::draw_then_park;
use gpui::{
    Context, FocusHandle, Focusable, IntoElement, Render, TestAppContext, VisualTestContext,
    Window, div, px,
};

use super::*;
use crate::init;

/// A toolbar 30 px tall, which can take focus.
struct Bar(FocusHandle);

impl Render for Bar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().h(px(30.)).track_focus(&self.0)
    }
}

impl Focusable for Bar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

fn diff_view(cx: &mut TestAppContext) -> (Entity<DiffView>, &mut VisualTestContext) {
    cx.update(init);
    let left = EditorModel::new(Buffer::new("a\nb\nc\nd\ne"), None);
    let right = EditorModel::new(Buffer::new("a\nB\nc\nD\ne"), Some("a.rs".into()));
    let (diff, cx) = cx.add_window_view(move |_, cx| {
        let left = DiffSide::new("Index", left).read_only();
        DiffView::new("a.rs", left, DiffSide::new("Working Tree", right), cx)
    });
    cx.update(|window, cx| window.focus(&diff.focus_handle(cx), cx));
    draw_then_park(cx);
    (diff, cx)
}

fn bar(cx: &mut VisualTestContext) -> Entity<Bar> {
    cx.update(|_, cx| cx.new(|cx| Bar(cx.focus_handle())))
}

fn header_top(cx: &mut VisualTestContext) -> f32 {
    let bounds = cx.debug_bounds("diff-header-left").expect("header drawn");
    f32::from(bounds.origin.y)
}

/// `f7` bound to the next change in the diff view's context. Another copy
/// of the helper in `diff_view_tests.rs`, whose module is out of this
/// card's scope.
fn bind_f7(cx: &mut VisualTestContext) {
    let user = format!(
        r#"
        [[bindings]]
        keys = "f7"
        command = "{NEXT_CHANGE}"
        context = "{KEY_CONTEXT}"
        "#
    );
    let path = std::path::Path::new(fe_keymap::DEFAULT_KEYMAP_PATH);
    let (default, _) = fe_keymap::KeymapLayer::parse(path, fe_keymap::DEFAULT_MACOS, None);
    let user_path = std::path::Path::new("keymap.toml");
    let (user, diagnostics) = fe_keymap::KeymapLayer::parse(user_path, &user, None);
    assert_eq!(diagnostics, []);
    let keymap = fe_keymap::Keymap::from_layers([default.unwrap(), user.unwrap()]);
    cx.update(|_, cx| crate::set_user_keymap(cx, keymap));
}

#[gpui::test]
fn toolbar_draws_above_the_headers(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view(cx);
    let without = header_top(cx);
    let toolbar = bar(cx);
    diff.update(cx, |diff, cx| diff.set_toolbar(Some(toolbar.into()), cx));
    draw_then_park(cx);
    assert!(diff.read_with(cx, |diff, _| diff.toolbar().is_some()));
    assert_eq!(header_top(cx), without + 30.);
    diff.update(cx, |diff, cx| diff.set_toolbar(None, cx));
    draw_then_park(cx);
    assert!(diff.read_with(cx, |diff, _| diff.toolbar().is_none()));
    assert_eq!(header_top(cx), without);
}

#[gpui::test]
fn set_title_renames_one_side(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view(cx);
    let tab = diff.read_with(cx, |diff, cx| diff.tab_title(cx));
    diff.update(cx, |diff, cx| diff.set_title(Side::Left, "3 days ago", cx));
    draw_then_park(cx);
    // What the headers draw.
    assert!(cx.debug_bounds("diff-header-left:3 days ago").is_some());
    assert!(cx.debug_bounds("diff-header-left:Index").is_none());
    assert!(cx.debug_bounds("diff-header-right:Working Tree").is_some());
    let titles = diff.read_with(cx, |diff, _| diff.titles());
    assert_eq!(
        titles,
        ["3 days ago", "Working Tree"].map(SharedString::from)
    );
    assert_eq!(diff.read_with(cx, |diff, cx| diff.tab_title(cx)), tab);
}

#[gpui::test]
fn keys_work_with_the_toolbar_focused(cx: &mut TestAppContext) {
    let (diff, cx) = diff_view(cx);
    let toolbar = bar(cx);
    let handle = toolbar.read_with(cx, |bar, _| bar.0.clone());
    diff.update(cx, |diff, cx| diff.set_toolbar(Some(toolbar.into()), cx));
    draw_then_park(cx);
    cx.update(|window, cx| window.focus(&handle, cx));
    draw_then_park(cx);
    bind_f7(cx);
    cx.simulate_keystrokes("f7");
    draw_then_park(cx);
    draw_then_park(cx);
    let right = diff.read_with(cx, |diff, _| diff.views[1].clone());
    assert_eq!(right.read_with(cx, |view, _| caret_row(view.model())), 1);
}
