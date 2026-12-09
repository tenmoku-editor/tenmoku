// SPDX-License-Identifier: Apache-2.0

//! The Scrubber: a press selects the nearest mark and a drag each one it
//! passes, once; the keys step and jump; a screen reader hears a slider
//! valued by the selected mark's label, which its actions step; and a lone
//! mark takes no input.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, ElementId, FocusHandle, IntoElement, Modifiers, MouseButton, ParentElement as _,
    Render, Role, Styled as _, TestAppContext, VisualTestContext, Window, accesskit, div, point,
    px,
};

use crate::{
    SCRUBBER_HEIGHT, Scrubber, ScrubberMark, ScrubberStyle, UI_SMALL, perform,
    scrubber::mark_layout,
};

/// A 400 px scrubber of `count` marks, noting what it reports.
struct Host {
    count: usize,
    selected: usize,
    reports: Vec<usize>,
    focus: FocusHandle,
    node: Rc<RefCell<Option<accesskit::Node>>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let marks = (0..self.count)
            .map(|ix| ScrubberMark {
                style: ix % 2,
                label: format!("Save {ix}").into(),
                group: Some(if ix < 2 { "Monday" } else { "Tuesday" }.into()),
            })
            .collect();
        let color = gpui::black();
        let styles = vec![
            ScrubberStyle {
                icon: None,
                color,
                height: px(8.),
            },
            ScrubberStyle {
                icon: Some(crate::Icon::X),
                color,
                height: px(12.),
            },
        ];
        let scrubber = Scrubber::new("history", "File history", marks, styles, self.selected)
            .track_focus(&self.focus)
            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                this.selected = *ix;
                this.reports.push(*ix);
                cx.notify();
            }))
            .element(window, cx);
        *self.node.borrow_mut() = scrubber.a11y_node();
        div().w(px(400.)).child(scrubber)
    }
}

fn open(count: usize, selected: usize, cx: &mut TestAppContext) -> &mut VisualTestContext {
    let (_, cx) = cx.add_window_view(|_, cx| Host {
        count,
        selected,
        reports: Vec::new(),
        focus: cx.focus_handle(),
        node: Rc::default(),
    });
    cx.run_until_parked();
    cx
}

fn host<R>(cx: &mut VisualTestContext, f: impl FnOnce(&Host) -> R) -> R {
    let view = cx.update(|window, _| window.root::<Host>().flatten().unwrap());
    view.read_with(cx, |host, _| f(host))
}

fn reports(cx: &mut VisualTestContext) -> Vec<usize> {
    host(cx, |host| host.reports.clone())
}

fn at(x: f32) -> gpui::Point<gpui::Pixels> {
    point(px(x), px(10.))
}

/// Presses at `from`, moves to `to` 5 px at a time, and releases.
fn drag(from: f32, to: f32, cx: &mut VisualTestContext) {
    let none = Modifiers::none();
    cx.simulate_mouse_down(at(from), MouseButton::Left, none);
    cx.run_until_parked();
    let mut x = from;
    while x < to {
        x = (x + 5.).min(to);
        cx.simulate_mouse_move(at(x), MouseButton::Left, none);
        cx.run_until_parked();
    }
    cx.simulate_mouse_up(at(to), MouseButton::Left, none);
    cx.run_until_parked();
}

fn focus(cx: &mut VisualTestContext) {
    let handle = host(cx, |host| host.focus.clone());
    cx.update(|window, cx| window.focus(&handle, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn click_selects_nearest_mark(cx: &mut TestAppContext) {
    // Marks at 12, 106, 200, 294 and 388.
    let cx = open(5, 0, cx);
    cx.simulate_click(point(px(210.), px(10.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(reports(cx), [2]);
}

#[gpui::test]
fn drag_reports_each_mark_once(cx: &mut TestAppContext) {
    let cx = open(5, 0, cx);
    drag(12., 388., cx);
    assert_eq!(reports(cx), [1, 2, 3, 4]);
    // Moving after the release reports nothing.
    cx.simulate_mouse_move(point(px(12.), px(10.)), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(reports(cx), [1, 2, 3, 4]);
}

#[gpui::test]
fn a_fast_drag_reports_every_mark_it_crosses(cx: &mut TestAppContext) {
    let cx = open(5, 0, cx);
    let (none, left) = (Modifiers::none(), MouseButton::Left);
    cx.simulate_mouse_down(at(12.), left, none);
    // One move from mark 0 to mark 4, then one back to mark 1.
    cx.simulate_mouse_move(at(388.), left, none);
    cx.run_until_parked();
    assert_eq!(reports(cx), [1, 2, 3, 4]);
    cx.simulate_mouse_move(at(106.), left, none);
    cx.run_until_parked();
    assert_eq!(reports(cx), [1, 2, 3, 4, 3, 2, 1]);
    cx.simulate_mouse_up(at(106.), left, none);
    cx.run_until_parked();
}

#[test]
fn icons_stay_in_the_marks_band() {
    // The band is what the label row leaves of the strip.
    let band = SCRUBBER_HEIGHT - UI_SMALL.line_height;
    for height in [0., 5., 12., 18., 40.] {
        for has_icon in [false, true] {
            let at = mark_layout(px(height), has_icon);
            let case = format!("a {height} px tick, icon {has_icon}");
            assert_eq!(
                at.tick_top + at.tick_height,
                band,
                "{case}: on the baseline"
            );
            assert!(at.tick_top >= px(0.), "{case}: tick in the strip");
            if let Some(icon_top) = at.icon_top {
                assert!(icon_top >= px(0.), "{case}: icon in the strip");
                assert!(
                    icon_top + px(12.) < at.tick_top,
                    "{case}: icon above the tick"
                );
            }
        }
    }
    // A 12 px tick under an icon is cut to what the band leaves it.
    assert_eq!(mark_layout(px(12.), true).tick_height, px(5.));
}

#[gpui::test]
fn keys_step_and_jump(cx: &mut TestAppContext) {
    let cx = open(5, 0, cx);
    focus(cx);
    cx.simulate_keystrokes("right right left end home");
    cx.run_until_parked();
    assert_eq!(reports(cx), [1, 2, 1, 4, 0]);
}

#[gpui::test]
fn slider_node_names_the_mark(cx: &mut TestAppContext) {
    let cx = open(5, 2, cx);
    let node = host(cx, |host| host.node.borrow().clone()).expect("a node");
    assert_eq!(node.role(), Role::Slider);
    assert_eq!(node.label(), Some("File history"));
    assert_eq!(node.numeric_value(), Some(2.));
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(4.));
    assert_eq!(node.value(), Some("Save 2"));

    let id = ElementId::from("history");
    assert!(cx.update(|window, cx| perform(window, &id, accesskit::Action::Increment, cx)));
    cx.run_until_parked();
    assert_eq!(reports(cx), [3]);
}

#[gpui::test]
fn single_mark_ignores_input(cx: &mut TestAppContext) {
    let cx = open(1, 0, cx);
    focus(cx);
    cx.simulate_keystrokes("right end left home pagedown");
    drag(12., 388., cx);
    cx.simulate_click(point(px(388.), px(10.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(reports(cx), Vec::<usize>::new());
}
