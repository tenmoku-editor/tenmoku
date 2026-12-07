// SPDX-License-Identifier: Apache-2.0

//! The design system's motion: its durations ([`MOTION_FAST`],
//! [`MOTION_BASE`], never over [`MOTION_MAX`]), its curve
//! ([`ease_out_cubic`]) and a [`Tween`] between two values.
//!
//! A view keeps a [`Tween`] and calls [`Tween::sample`] each time it draws.
//! While the tween runs, each sample asks for the window's next frame, at
//! the display's own rate (unlike a [`Spinner`](crate::Spinner), which is
//! held to 60 a second); once it has ended it asks for nothing. Its time is
//! the background executor's clock, so GPUI test mode drives it.
//!
//! A tween is settled (every sample is its end, and asks for no frame) with
//! reduced motion (`App::reduce_motion`), while a screenshot is captured
//! (`kiln_platform::SettleMotion`), and in tests:
//!
//! - Apps animate by default, with no switch to turn on.
//! - With this crate's `test-support` feature (or in its own unit tests)
//!   tweens are settled at once, so a test reads the end state on the next
//!   frame without advancing the clock. A test of the motion itself calls
//!   [`set_motion`]`(true, cx)` first. A crate whose tests rely on this
//!   enables the feature in its `[dev-dependencies]` only.

use std::time::{Duration, Instant};

use gpui::{App, Global, Window};
use kiln_platform::SettleMotion;

/// `motion.fast`: small changes, such as a fade.
pub const MOTION_FAST: Duration = Duration::from_millis(80);

/// `motion.base`: things that travel, such as a scroll.
pub const MOTION_BASE: Duration = Duration::from_millis(150);

/// The longest any tween runs.
pub const MOTION_MAX: Duration = Duration::from_millis(200);

/// Fast at first, slowing into the end: `t` from 0 to 1 (clamped).
pub fn ease_out_cubic(t: f32) -> f32 {
    let left = 1. - t.clamp(0., 1.);
    1. - left * left * left
}

/// What [`set_motion`] chose.
struct Motion(bool);

impl Global for Motion {}

/// Turns tweens' motion on or off, over the default: on, except with the
/// `test-support` feature (see the module docs). For tests.
pub fn set_motion(on: bool, cx: &mut App) {
    cx.set_global(Motion(on));
    cx.refresh_windows();
}

/// Whether every tween draws at its end.
fn settled(cx: &App) -> bool {
    let on = cx
        .try_global::<Motion>()
        .map_or(!cfg!(any(test, feature = "test-support")), |motion| {
            motion.0
        });
    !on || cx.reduce_motion() || cx.try_global::<SettleMotion>().is_some_and(|s| s.0)
}

/// A value on its way from one number to another along
/// [`ease_out_cubic`].
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    started: Instant,
    duration: Duration,
}

/// A [`Tween`] as it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TweenSample {
    pub value: f32,
    /// Whether it has reached its end.
    pub done: bool,
}

impl Tween {
    /// A tween starting now, over `duration` or [`MOTION_MAX`] if that's
    /// shorter.
    pub fn new(from: f32, to: f32, duration: Duration, cx: &App) -> Self {
        Self {
            from,
            to,
            started: cx.background_executor().now(),
            duration: duration.min(MOTION_MAX),
        }
    }

    /// Where it is now, asking for the next frame (the current view drawn
    /// again) unless it has ended. Call it only while drawing: from
    /// `render`, `prepaint` or `paint`.
    pub fn sample(&self, window: &Window, cx: &App) -> TweenSample {
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.started);
        if elapsed >= self.duration || settled(cx) {
            return TweenSample {
                value: self.to,
                done: true,
            };
        }
        window.request_animation_frame();
        let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        TweenSample {
            value: self.from + (self.to - self.from) * ease_out_cubic(t),
            done: false,
        }
    }
}
