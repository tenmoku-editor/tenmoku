//! What each draw helper runs around its frame, seen by a probe view: a task
//! pending before the frame sets `ready`, which the frame records, and each
//! frame starts a task that counts `after`.

use gpui::{
    AnyView, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, StyleRefinement, TestAppContext, VisualTestContext,
    Window, div,
};

use fe_test_support::{
    draw, draw_frame, draw_refreshed, draw_then_park, park_then_draw, press, type_text,
};

struct Probe {
    focus: FocusHandle,
    /// Set by the task [`pend`] starts.
    ready: bool,
    /// What each frame saw `ready` as, and the keys it saw typed.
    frames: Vec<(bool, String)>,
    /// How many of the tasks the frames started have run.
    after: usize,
    /// The keys pressed, a character each.
    keys: String,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frames.push((self.ready, self.keys.clone()));
        cx.spawn(async move |this, cx| this.update(cx, |probe, _| probe.after += 1).ok())
            .detach();
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|probe, event: &KeyDownEvent, _, _| {
                probe.keys.push_str(&event.keystroke.key);
            }))
            .child("probe")
    }
}

/// A focused probe in a window, its first frames drawn and their tasks run.
fn probe(cx: &mut TestAppContext) -> (Entity<Probe>, &mut VisualTestContext) {
    let (probe, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Probe {
            focus,
            ready: false,
            frames: Vec::new(),
            after: 0,
            keys: String::new(),
        }
    });
    draw(cx);
    probe.update(cx, |probe, _| {
        probe.frames.clear();
        probe.after = 0;
    });
    (probe, cx)
}

/// Starts a task that sets `ready`, left pending.
fn pend(probe: &Entity<Probe>, cx: &mut VisualTestContext) {
    probe.update(cx, |_, cx| {
        cx.spawn(async move |this, cx| this.update(cx, |probe, _| probe.ready = true).ok())
            .detach();
    });
}

/// What the frames saw `ready` as, and how many of their tasks ran.
fn seen(probe: &Entity<Probe>, cx: &mut VisualTestContext) -> (Vec<bool>, usize) {
    probe.read_with(cx, |probe, _| {
        let ready = probe.frames.iter().map(|(ready, _)| *ready).collect();
        (ready, probe.after)
    })
}

#[gpui::test]
fn draw_parks_before_and_after_the_frame(cx: &mut TestAppContext) {
    let (probe, cx) = probe(cx);
    pend(&probe, cx);
    draw(cx);
    assert_eq!(seen(&probe, cx), (vec![true], 1));
}

#[gpui::test]
fn draw_frame_draws_without_parking(cx: &mut TestAppContext) {
    let (probe, cx) = probe(cx);
    pend(&probe, cx);
    draw_frame(cx);
    assert_eq!(seen(&probe, cx), (vec![false], 0));
}

#[gpui::test]
fn park_then_draw_parks_only_before_the_frame(cx: &mut TestAppContext) {
    let (probe, cx) = probe(cx);
    pend(&probe, cx);
    park_then_draw(cx);
    assert_eq!(seen(&probe, cx), (vec![true], 0));
}

#[gpui::test]
fn draw_then_park_parks_only_after_the_frame(cx: &mut TestAppContext) {
    let (probe, cx) = probe(cx);
    pend(&probe, cx);
    draw_then_park(cx);
    assert_eq!(seen(&probe, cx), (vec![false], 1));
}

#[gpui::test]
fn press_draws_after_the_keystrokes(cx: &mut TestAppContext) {
    let (probe, cx) = probe(cx);
    press("a b", cx);
    let frames = probe.read_with(cx, |probe, _| probe.frames.clone());
    assert_eq!(frames.last(), Some(&(false, "ab".to_owned())));
}

#[gpui::test]
fn type_text_inserts_and_draws(cx: &mut TestAppContext) {
    let (probe, cx) = probe(cx);
    type_text("hi", cx);
    let frames = probe.read_with(cx, |probe, _| probe.frames.clone());
    assert_eq!(frames.last(), Some(&(false, "hi".to_owned())));
}

/// A view that counts its renders, drawn cached in a [`Holder`].
struct Counted(usize);

impl Render for Counted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0 += 1;
        div().child("counted")
    }
}

struct Holder(Entity<Counted>);

impl Render for Holder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(AnyView::from(self.0.clone()).cached(StyleRefinement::default()))
    }
}

/// How many times the cached view renders in a frame `draw_with` draws.
fn cached_renders(draw_with: fn(&mut VisualTestContext), cx: &mut TestAppContext) -> usize {
    let counted = cx.new(|_| Counted(0));
    let (_, cx) = cx.add_window_view(|_, _| Holder(counted.clone()));
    draw(cx);
    let before = counted.read_with(cx, |counted, _| counted.0);
    draw_with(cx);
    counted.read_with(cx, |counted, _| counted.0) - before
}

#[gpui::test]
fn draw_refreshed_renders_cached_views_afresh(cx: &mut TestAppContext) {
    assert_eq!(cached_renders(draw, cx), 0);
    assert_eq!(cached_renders(draw_refreshed, cx), 1);
}
