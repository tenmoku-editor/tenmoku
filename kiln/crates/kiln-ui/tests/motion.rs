// SPDX-License-Identifier: Apache-2.0

//! kiln-ui's motion: the curve, and a [`Tween`] under GPUI test mode's
//! clock, with reduced motion, in a screenshot capture and in tests that
//! leave motion off.

use std::{sync::Arc, time::Duration};

use gpui::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, NoopTextSystem, Render,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use kiln_platform::screenshots::Settle;
use kiln_ui::{
    MOTION_BASE, MOTION_FAST, MOTION_MAX, Tween, TweenSample, ease_out_cubic, set_motion,
};

/// A view that samples its tween as it draws.
#[derive(Default)]
struct Host {
    tween: Option<Tween>,
    samples: Vec<TweenSample>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(tween) = self.tween {
            self.samples.push(tween.sample(window, cx));
        }
        div()
    }
}

fn running(value: f32) -> TweenSample {
    TweenSample { value, done: false }
}

fn ended(value: f32) -> TweenSample {
    TweenSample { value, done: true }
}

/// Starts a tween from 10 to 20 in a new window: the view, and its samples
/// so far.
fn start(
    cx: &mut TestAppContext,
    duration: Duration,
) -> (gpui::Entity<Host>, &mut VisualTestContext) {
    let (host, cx) = cx.add_window_view(|_, _| Host::default());
    cx.run_until_parked();
    host.update(cx, |host, cx| {
        host.tween = Some(Tween::new(10., 20., duration, cx));
        cx.notify();
    });
    cx.run_until_parked();
    (host, cx)
}

/// Moves the clock on by `gap` and delivers a frame: how many asked for
/// it, and what was sampled in it.
fn frame(
    host: &gpui::Entity<Host>,
    gap: Duration,
    cx: &mut VisualTestContext,
) -> (usize, Vec<TweenSample>) {
    host.update(cx, |host, _| host.samples.clear());
    cx.executor().advance_clock(gap);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    (asked, host.update(cx, |host, _| host.samples.clone()))
}

fn samples(host: &gpui::Entity<Host>, cx: &mut VisualTestContext) -> Vec<TweenSample> {
    host.update(cx, |host, _| host.samples.clone())
}

#[test]
fn the_curve_eases_out() {
    assert_eq!(ease_out_cubic(0.), 0.);
    assert_eq!(ease_out_cubic(1.), 1.);
    assert_eq!(ease_out_cubic(0.5), 0.875);
    let steps: Vec<f32> = (0..=1000)
        .map(|i| ease_out_cubic(i as f32 / 1000.))
        .collect();
    assert!(steps.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(MOTION_FAST, Duration::from_millis(80));
    assert_eq!(MOTION_BASE, Duration::from_millis(150));
    assert_eq!(MOTION_MAX, Duration::from_millis(200));
}

#[gpui::test]
fn a_tween_runs_to_its_end_then_asks_for_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| set_motion(true, cx));
    let (host, cx) = start(cx, MOTION_BASE);
    assert_eq!(samples(&host, cx).last(), Some(&running(10.)));

    let (asked, drawn) = frame(&host, MOTION_BASE / 2, cx);
    assert!(asked > 0);
    assert_eq!(drawn.last(), Some(&running(10. + 10. * 0.875)));

    let (asked, drawn) = frame(&host, MOTION_BASE / 2, cx);
    assert!(asked > 0);
    assert_eq!(drawn.last(), Some(&ended(20.)));

    let (asked, drawn) = frame(&host, MOTION_BASE, cx);
    assert_eq!((asked, drawn), (0, Vec::new()));
}

#[gpui::test]
fn it_is_drawn_on_every_frame_of_a_fast_display(cx: &mut TestAppContext) {
    cx.update(|cx| set_motion(true, cx));
    let (host, cx) = start(cx, MOTION_BASE);
    let mut last = 10.;
    // 8 ms apart, as at 120 Hz: all 18 before the end.
    for at in 1..=18 {
        let (asked, drawn) = frame(&host, Duration::from_millis(8), cx);
        assert!(asked > 0, "frame {at}");
        let sample = drawn.last().expect("drawn again");
        assert!(
            sample.value > last && !sample.done,
            "frame {at}: {sample:?}"
        );
        last = sample.value;
    }
}

#[gpui::test]
fn no_tween_outlasts_the_cap(cx: &mut TestAppContext) {
    cx.update(|cx| set_motion(true, cx));
    let (host, cx) = start(cx, Duration::from_secs(5));
    let (_, drawn) = frame(&host, MOTION_MAX, cx);
    assert_eq!(drawn.last(), Some(&ended(20.)));
}

#[gpui::test]
fn reduced_motion_starts_at_the_end(cx: &mut TestAppContext) {
    cx.update(|cx| {
        set_motion(true, cx);
        cx.set_reduce_motion(true);
    });
    let (host, cx) = start(cx, MOTION_BASE);
    let drawn = samples(&host, cx);
    assert_eq!(drawn.first(), Some(&ended(20.)));
    assert_eq!(frame(&host, Duration::ZERO, cx).0, 0);
}

#[gpui::test]
fn tests_leave_motion_off_unless_they_turn_it_on(cx: &mut TestAppContext) {
    // By default settled with `test-support`, as apps' builds are not.
    let (host, cx) = start(cx, MOTION_BASE);
    let settled = cfg!(feature = "test-support");
    assert_eq!(samples(&host, cx)[0].done, settled);

    cx.update(|_, cx| set_motion(false, cx));
    cx.run_until_parked();
    host.update(cx, |host, cx| {
        host.samples.clear();
        host.tween = Some(Tween::new(10., 20., MOTION_BASE, cx));
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(samples(&host, cx).first(), Some(&ended(20.)));
}

#[test]
fn a_screenshot_capture_draws_the_end() {
    let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem));
    cx.update(|cx| set_motion(true, cx));
    let window = cx
        .open_window(size(px(100.), px(100.)), |_, cx| {
            cx.new(|_| Host::default())
        })
        .unwrap();
    let host = window.update(&mut cx, |_, _, cx| cx.entity()).unwrap();
    cx.update(|cx| {
        host.update(cx, |host, cx| {
            host.tween = Some(Tween::new(10., 20., MOTION_BASE, cx));
            cx.notify();
        })
    });
    cx.run_until_parked();
    let before = cx.update(|cx| host.read(cx).samples.clone());
    assert_eq!(before.last(), Some(&running(10.)));
    cx.update(|cx| host.update(cx, |host, _| host.samples.clear()));

    // With no renderer there's no image; what was drawn is what counts.
    let _ = Settle::new().capture(&mut cx, window.into());
    let drawn = cx.update(|cx| host.read(cx).samples.clone());
    assert!(!drawn.is_empty());
    assert!(drawn.iter().all(|s| *s == ended(20.)), "{drawn:?}");
}
