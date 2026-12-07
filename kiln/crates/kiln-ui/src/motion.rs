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
//!
//! For a profiler, every tween drawn leaves a mark: [`take_tween_frames`]
//! gives each frame drawn with a tween still running, and the frame after
//! the last of them, the first in which it's done. An animation runs from
//! the first of those frames to that one, however long a frame between
//! them took.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use gpui::{App, Global, Window, WindowId};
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
            mark_drawn(window, cx, false);
            return TweenSample {
                value: self.to,
                done: true,
            };
        }
        window.request_animation_frame();
        mark_drawn(window, cx, true);
        let t = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        TweenSample {
            value: self.from + (self.to - self.from) * ease_out_cubic(t),
            done: false,
        }
    }
}

/// A frame drawn with a tween still running, or the frame after the last
/// such frame: see [`take_tween_frames`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TweenFrame {
    /// The window it was drawn in.
    pub window: WindowId,
    /// When the first tween in it was drawn, on the background executor's
    /// clock (as a [`Tween`]'s own time is); with none drawn in it (its view
    /// gone), when it began.
    pub at: Instant,
    /// Whether a tween was drawn in it still running. One that wasn't
    /// follows the last that was: the first frame with the tweens done.
    pub running: bool,
}

/// What [`take_tween_frames`] returns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TweenFrames {
    /// Oldest first, every window's together: each window's animations are
    /// its own.
    pub frames: Vec<TweenFrame>,
    /// How many older frames were dropped, past [`KEPT_TWEEN_FRAMES`].
    pub dropped: usize,
}

/// How many [`TweenFrame`]s are kept until they're taken: over half a
/// minute of tweens at 120 Hz.
pub const KEPT_TWEEN_FRAMES: usize = 4096;

/// The tween frames drawn since the last call, on this thread (the app's).
pub fn take_tween_frames() -> TweenFrames {
    MARKS.with_borrow_mut(|marks| TweenFrames {
        frames: marks.frames.drain(..).collect(),
        dropped: std::mem::take(&mut marks.dropped),
    })
}

#[derive(Default)]
struct Marks {
    /// Each window's frame while it's drawn, until a task after its draw
    /// closes it.
    open: HashMap<WindowId, OpenFrame>,
    frames: VecDeque<TweenFrame>,
    dropped: usize,
}

struct OpenFrame {
    /// The first tween drawn in it.
    at: Option<Instant>,
    /// When it began, for one opened at the start of a frame.
    began: Instant,
    running: bool,
    /// Whether the frame after it is to be noted: once a tween is drawn
    /// running, as it asks for that frame anyway.
    next_noted: bool,
}

thread_local! {
    static MARKS: RefCell<Marks> = RefCell::default();
}

/// Notes a tween drawn in `window`'s frame, `running` or done.
///
/// The frame is closed by a task on the app's thread, which runs once the
/// draw is over without asking for a frame. One with a tween running also
/// notes the frame after it from that frame's start (a callback that costs
/// nothing, the tween having asked for the frame), so the first frame with
/// the tweens done is noted even if none is drawn in it. A tween drawn done
/// asks for nothing more, and outside a noted frame isn't noted.
fn mark_drawn(window: &Window, cx: &App, running: bool) {
    let id = window.window_handle().window_id();
    let now = cx.background_executor().now();
    let (opened, note_next) = MARKS.with_borrow_mut(|marks| {
        // A tween drawn done counts only in a frame already noted: one
        // with a tween running, or the frame after one.
        if !running && !marks.open.contains_key(&id) {
            return (false, false);
        }
        let mut opened = false;
        let frame = marks.open.entry(id).or_insert_with(|| {
            opened = true;
            OpenFrame {
                at: None,
                began: now,
                running: false,
                next_noted: false,
            }
        });
        frame.at.get_or_insert(now);
        frame.running |= running;
        let note_next = running && !frame.next_noted;
        frame.next_noted |= note_next;
        (opened, note_next)
    });
    if opened {
        close_after_draw(id, cx);
    }
    if note_next {
        window.on_next_frame(move |_, cx| frame_began(id, cx));
    }
}

/// Opens `id`'s frame as it begins, after one with a tween running.
fn frame_began(id: WindowId, cx: &mut App) {
    let now = cx.background_executor().now();
    let opened = MARKS.with_borrow_mut(|marks| {
        let mut opened = false;
        marks.open.entry(id).or_insert_with(|| {
            opened = true;
            OpenFrame {
                at: None,
                began: now,
                running: false,
                next_noted: false,
            }
        });
        opened
    });
    if opened {
        close_after_draw(id, cx);
    }
}

/// Closes `id`'s frame once the draw going on is over.
fn close_after_draw(id: WindowId, cx: &App) {
    cx.foreground_executor()
        .spawn(async move {
            MARKS.with_borrow_mut(|marks| {
                let Some(frame) = marks.open.remove(&id) else {
                    return;
                };
                if marks.frames.len() == KEPT_TWEEN_FRAMES {
                    marks.frames.pop_front();
                    marks.dropped += 1;
                }
                marks.frames.push_back(TweenFrame {
                    window: id,
                    at: frame.at.unwrap_or(frame.began),
                    running: frame.running,
                });
            })
        })
        .detach();
}
