// SPDX-License-Identifier: Apache-2.0

//! Toasts' motion (T2119 motion 4): a new toast slides up 8 px into its
//! place and fades in over `motion.base` (150 ms), the toasts above it in
//! their new places on its first frame; one dismissed or expired fades out
//! where it was over `motion.fast` (80 ms), the toasts left in their places
//! on the next frame. With Reduce Motion each is in its final state on its
//! first frame, asking for no frames. Read off the test clock.

use std::time::Duration;

use fe_command::CommandId;
use fe_gpui::{EditorSettings, EditorTheme};
use fe_test_support::draw;
use fe_ui::{MOTION_BASE, MOTION_FAST, Role, ease_out_cubic, nodes, set_motion};
use fe_workbench::{Launch, Workbench};
use gpui::{
    Bounds, Entity, Focusable as _, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};

/// A rootless workbench in an active window, motion on, and Reduce Motion
/// as `reduced` says.
fn opened(reduced: bool, cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    // See palette_ghost_text.rs: no config directory, no watcher threads.
    for var in ["FASTEDIT_CONFIG_DIR", "XDG_CONFIG_HOME", "HOME"] {
        // SAFETY: no other thread is running yet to read the environment.
        unsafe { std::env::remove_var(var) };
    }
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        set_motion(true, cx);
        cx.set_reduce_motion(reduced);
    });
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(cx);
    settle(cx);
    (workbench, cx)
}

fn notify(level: log::Level, message: &str, cx: &mut VisualTestContext) {
    let message = message.to_owned();
    cx.update(|_, cx| Workbench::notify(cx, level, message, None));
}

/// Moves the clock on by `gap` and delivers the next frame: how many
/// asked for it.
fn next_frame(gap: Duration, cx: &mut VisualTestContext) -> usize {
    cx.executor().advance_clock(gap);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    draw(cx);
    asked
}

/// Delivers frames until none is asked for.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..40 {
        if next_frame(Duration::from_millis(16), cx) == 0 {
            return;
        }
    }
    panic!("the frames don't settle");
}

/// Each toast drawn: its message and opacity, those shown top to bottom,
/// then those fading out.
fn looks(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(String, f32)> {
    workbench.read_with(cx, |workbench, cx| workbench.drawn_toasts(cx))
}

fn look(message: &str, opacity: f32) -> (String, f32) {
    (message.to_owned(), opacity)
}

/// Where toast `ix` (by the order pushed, from 0) was drawn, if it was.
fn toast(ix: usize, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(["toast-0", "toast-1", "toast-2", "toast-3"][ix])
}

/// The toasts' accessibility nodes: each toast's `Alert` by its message,
/// and how many buttons there are.
fn toast_nodes(cx: &mut VisualTestContext) -> (Vec<String>, usize) {
    let drawn = cx.update(|window, cx| nodes(window, cx));
    let alerts = (drawn.iter())
        .filter(|node| node.role == Role::Alert)
        .map(|node| node.label.to_string())
        .collect();
    let buttons = (drawn.iter())
        .filter(|node| node.role == Role::Button && node.label == "Dismiss")
        .count();
    (alerts, buttons)
}

fn down(bounds: Bounds<Pixels>, by: Pixels) -> Bounds<Pixels> {
    Bounds {
        origin: bounds.origin + point(px(0.), by),
        size: bounds.size,
    }
}

#[gpui::test]
fn a_new_toast_slides_up_and_fades_in_over_motion_base(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    notify(log::Level::Error, "One", cx);
    settle(cx);
    let alone = toast(0, cx).expect("One drawn");
    assert_eq!(looks(&workbench, cx), [look("One", 1.)]);

    // Its first frame: 8 px below its place at opacity 0, the toast above
    // already in its new place.
    notify(log::Level::Error, "Two", cx);
    draw(cx);
    let first = (toast(0, cx).unwrap(), toast(1, cx).unwrap());
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Two", 0.)]);
    assert!(first.0.origin.y < alone.origin.y, "One moved up for it");

    // Half way through motion.base: along ease-out cubic, 0.875 of the
    // way, so 1 px below.
    assert!(next_frame(MOTION_BASE / 2, cx) > 0);
    assert_eq!(ease_out_cubic(0.5), 0.875);
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Two", 0.875)]);
    let half = (toast(0, cx).unwrap(), toast(1, cx).unwrap());

    // At 150 ms, in its place, asking for nothing more.
    assert!(next_frame(MOTION_BASE / 2, cx) > 0);
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Two", 1.)]);
    let end = (toast(0, cx).unwrap(), toast(1, cx).unwrap());
    assert_eq!(next_frame(Duration::from_millis(16), cx), 0);

    assert_eq!(first, (end.0, down(end.1, px(8.))));
    assert_eq!(half, (end.0, down(end.1, px(1.))));
}

#[gpui::test]
fn a_dismissed_toast_fades_out_over_motion_fast_the_rest_in_place_at_once(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    for message in ["One", "Two", "Three"] {
        notify(log::Level::Error, message, cx);
    }
    settle(cx);
    let before: Vec<_> = (0..3).map(|ix| toast(ix, cx).unwrap()).collect();

    // Two's close button: Two stays where it was, fading, out of the
    // layout, One moved down into its new place on the next frame.
    let close = cx
        .debug_bounds("icon-button:toast-close-1")
        .expect("Two's close button");
    cx.simulate_click(close.center(), Modifiers::none());
    draw(cx);
    assert_eq!(
        looks(&workbench, cx),
        [look("One", 1.), look("Three", 1.), look("Two", 1.)]
    );
    assert_eq!(toast(1, cx), Some(before[1]));
    assert_eq!(toast(2, cx), Some(before[2]));
    let moved = toast(0, cx).unwrap();
    assert!(moved.origin.y > before[0].origin.y, "One moved down");
    // Only a picture of it: no node, nor its close button's.
    assert_eq!(toast_nodes(cx), (vec!["One".into(), "Three".into()], 2));

    // Half way through motion.fast, an eighth of it left.
    assert!(next_frame(MOTION_FAST / 2, cx) > 0);
    assert_eq!(
        looks(&workbench, cx),
        [look("One", 1.), look("Three", 1.), look("Two", 0.125)]
    );
    assert_eq!(toast(1, cx), Some(before[1]));
    assert_eq!(toast(0, cx), Some(moved));

    // At 80 ms it's gone, and nothing more is asked for.
    next_frame(MOTION_FAST / 2, cx);
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Three", 1.)]);
    assert_eq!(toast(1, cx), None);
    assert_eq!(next_frame(Duration::from_millis(16), cx), 0);
    assert_eq!(toast(0, cx), Some(moved));
    assert_eq!(toast(2, cx), Some(before[2]));
}

#[gpui::test]
fn a_waiting_toast_slides_in_as_the_one_it_replaces_fades_out(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    // Three show; the fourth waits for room.
    for message in ["One", "Two", "Three", "Four"] {
        notify(log::Level::Error, message, cx);
    }
    settle(cx);
    assert_eq!(toast(3, cx), None);
    let before: Vec<_> = (0..3).map(|ix| toast(ix, cx).unwrap()).collect();

    let close = cx
        .debug_bounds("icon-button:toast-close-1")
        .expect("Two's close button");
    cx.simulate_click(close.center(), Modifiers::none());
    draw(cx);
    assert_eq!(
        looks(&workbench, cx),
        [
            look("One", 1.),
            look("Three", 1.),
            look("Four", 0.),
            look("Two", 1.)
        ]
    );
    // Two fades where it was, Four arriving below.
    assert_eq!(toast(1, cx), Some(before[1]));
    let first = (
        toast(0, cx).unwrap(),
        toast(2, cx).unwrap(),
        toast(3, cx).unwrap(),
    );
    assert!(next_frame(MOTION_FAST / 2, cx) > 0);
    assert_eq!(toast(1, cx), Some(before[1]));

    // Two goes at 80 ms, Four in place at 150 ms.
    next_frame(MOTION_FAST / 2, cx);
    assert_eq!(toast(1, cx), None);
    next_frame(MOTION_BASE - MOTION_FAST, cx);
    assert_eq!(
        looks(&workbench, cx),
        [look("One", 1.), look("Three", 1.), look("Four", 1.)]
    );
    let end = (
        toast(0, cx).unwrap(),
        toast(2, cx).unwrap(),
        toast(3, cx).unwrap(),
    );
    assert_eq!(first, (end.0, end.1, down(end.2, px(8.))));
    assert_eq!(next_frame(Duration::from_millis(16), cx), 0);
}

#[gpui::test]
fn a_toast_dismissed_as_it_arrives_fades_out_from_where_it_was_drawn(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    notify(log::Level::Error, "One", cx);
    settle(cx);
    notify(log::Level::Error, "Two", cx);
    draw(cx);
    // Half way in: 0.875 of the way, 1 px below its place.
    next_frame(MOTION_BASE / 2, cx);
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Two", 0.875)]);
    let arriving = toast(1, cx).unwrap();

    let close = cx
        .debug_bounds("icon-button:toast-close-1")
        .expect("Two's close button");
    cx.simulate_click(close.center(), Modifiers::none());
    draw(cx);
    // It goes on from there, where it was, the 80 ms out from 0.875.
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Two", 0.875)]);
    assert_eq!(toast(1, cx), Some(arriving));
    next_frame(MOTION_FAST / 2, cx);
    assert_eq!(
        looks(&workbench, cx),
        [look("One", 1.), look("Two", 0.875 * 0.125)]
    );
    assert_eq!(toast(1, cx), Some(arriving));
    next_frame(MOTION_FAST / 2, cx);
    assert_eq!(looks(&workbench, cx), [look("One", 1.)]);
    assert_eq!(next_frame(Duration::from_millis(16), cx), 0);
}

#[gpui::test]
fn a_toast_scrolled_out_of_sight_fades_out_in_the_clip_it_was_drawn_in(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    // A short window, so three tall toasts are more than the room: the
    // column scrolls to the newest, the oldest cut off at its top.
    cx.simulate_resize(size(px(900.), px(300.)));
    draw(cx);
    let tall = |name: &str| format!("{name}\n2\n3\n4\n5\n6\n7\n8");
    notify(log::Level::Info, &tall("One"), cx);
    let pushed = cx.executor().now();
    notify(log::Level::Error, &tall("Two"), cx);
    notify(log::Level::Error, &tall("Three"), cx);
    settle(cx);
    let column = cx.debug_bounds("toasts").expect("the column");
    let one = toast(0, cx).expect("One drawn");
    assert!(
        one.top() < column.top(),
        "One is cut off: {one:?} in {column:?}"
    );

    // One expires: it fades where it was, in the column's clip as it was,
    // though the column, now shorter, moved.
    let lifetime = Duration::from_secs(6);
    let left = (pushed + lifetime).saturating_duration_since(cx.executor().now());
    cx.executor().advance_clock(left);
    draw(cx);
    assert_eq!(looks(&workbench, cx).len(), 3);
    assert_eq!(toast(0, cx), Some(one));
    assert_eq!(cx.debug_bounds("toast-clip-0"), Some(column));
    next_frame(MOTION_FAST, cx);
    assert_eq!(toast(0, cx), None);
    assert_eq!(cx.debug_bounds("toast-clip-0"), None);
}

#[gpui::test]
fn a_toast_with_an_action_fades_out_as_it_was_drawn_its_buttons_inert(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    // Long enough to wrap beside its close button.
    let message = "The build finished with warnings in several crates of the \
                   workspace, which may want a look before the next run";
    let push = |text: &str, cx: &mut VisualTestContext| {
        let action = CommandId::parse("tasks.rerun_last").expect("a command ID");
        let (text, rerun) = (text.to_owned(), ("Rerun".to_owned(), action));
        cx.update(|_, cx| {
            Workbench::notify_from(cx, log::Level::Error, "task", text, None, Some(rerun));
        });
    };
    push("Short", cx);
    push(message, cx);
    settle(cx);
    let parts = [
        "toast-1",
        "toast-icon-1",
        "toast-action-1",
        "icon-button:toast-close-1",
    ];
    let before: Vec<_> = (parts.iter())
        .map(|part| cx.debug_bounds(part).expect(part))
        .collect();
    assert_eq!(
        toast_nodes(cx),
        (vec!["Short".into(), message.to_owned()], 2)
    );
    let short = toast(0, cx).unwrap();
    assert!(before[0].size.height > short.size.height, "it wraps");

    let close = before[3];
    cx.simulate_click(close.center(), Modifiers::none());
    draw(cx);
    // Every part where it was, its buttons drawn but not buttons to a
    // screen reader, nor clickable.
    assert_eq!(
        looks(&workbench, cx),
        [look("Short", 1.), look(message, 1.)]
    );
    let fading: Vec<_> = parts.iter().map(|part| cx.debug_bounds(part)).collect();
    assert_eq!(fading, before.iter().copied().map(Some).collect::<Vec<_>>());
    assert_eq!(toast_nodes(cx), (vec!["Short".into()], 1));
    next_frame(MOTION_FAST, cx);
    assert_eq!(looks(&workbench, cx), [look("Short", 1.)]);
}

#[gpui::test]
fn a_toast_fades_out_with_its_more_menu_as_drawn_while_another_opens(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    for message in ["First", "Second"] {
        let titles = ["Install", "Not now", "Never"].map(String::from).to_vec();
        cx.update(|_, cx| Workbench::ask_in_toast(cx, message.into(), titles));
    }
    settle(cx);
    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, Modifiers::none());
    };
    click("toast-more-0", cx);
    settle(cx);
    let parts = [
        "toast-0",
        "toast-more-menu-0",
        "toast-more-item-0-1",
        "toast-more-item-0-2",
        "icon-button:toast-close-0",
    ];
    let before: Vec<_> = (parts.iter())
        .map(|part| cx.debug_bounds(part).expect(part))
        .collect();

    // Dismissed with its menu open, then the other's menu opened as it
    // fades: it fades with its menu open, every part where it was.
    click("icon-button:toast-close-0", cx);
    draw(cx);
    click("toast-more-1", cx);
    draw(cx);
    assert!(
        cx.debug_bounds("toast-more-menu-1").is_some(),
        "the other's opened"
    );
    assert_eq!(
        looks(&workbench, cx),
        [look("Second", 1.), look("First", 1.)]
    );
    let fading: Vec<_> = parts.iter().map(|part| cx.debug_bounds(part)).collect();
    assert_eq!(fading, before.iter().copied().map(Some).collect::<Vec<_>>());
    next_frame(MOTION_FAST / 2, cx);
    let fading: Vec<_> = parts.iter().map(|part| cx.debug_bounds(part)).collect();
    assert_eq!(fading, before.iter().copied().map(Some).collect::<Vec<_>>());
    next_frame(MOTION_FAST, cx);
    assert_eq!(looks(&workbench, cx), [look("Second", 1.)]);
}

#[gpui::test]
fn an_expired_toast_fades_out_over_motion_fast_the_rest_in_place_at_once(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(false, cx);
    // An error stays; the info below it goes after its lifetime.
    notify(log::Level::Error, "Stays", cx);
    notify(log::Level::Info, "Goes", cx);
    let pushed = cx.executor().now();
    settle(cx);
    let before = (toast(0, cx).unwrap(), toast(1, cx).unwrap());

    // To its lifetime's end (6 s), where the frame it goes in is drawn.
    let lifetime = Duration::from_secs(6);
    let left = (pushed + lifetime).saturating_duration_since(cx.executor().now());
    cx.executor().advance_clock(left);
    draw(cx);
    assert_eq!(looks(&workbench, cx), [look("Stays", 1.), look("Goes", 1.)]);
    assert_eq!(toast(1, cx), Some(before.1));
    let moved = toast(0, cx).unwrap();
    assert!(moved.origin.y > before.0.origin.y, "moved down at once");

    assert!(next_frame(MOTION_FAST / 2, cx) > 0);
    assert_eq!(
        looks(&workbench, cx),
        [look("Stays", 1.), look("Goes", 0.125)]
    );
    next_frame(MOTION_FAST / 2, cx);
    assert_eq!(looks(&workbench, cx), [look("Stays", 1.)]);
    assert_eq!(toast(1, cx), None);
    assert_eq!(toast(0, cx), Some(moved));
    assert_eq!(next_frame(Duration::from_millis(16), cx), 0);
}

#[gpui::test]
fn with_reduce_motion_toasts_are_in_place_at_once_asking_for_no_frames(cx: &mut TestAppContext) {
    let (workbench, cx) = opened(true, cx);
    notify(log::Level::Error, "One", cx);
    notify(log::Level::Error, "Two", cx);
    draw(cx);
    assert_eq!(looks(&workbench, cx), [look("One", 1.), look("Two", 1.)]);
    let first = (toast(0, cx).unwrap(), toast(1, cx).unwrap());
    assert_eq!(next_frame(Duration::ZERO, cx), 0);
    next_frame(MOTION_BASE * 2, cx);
    assert_eq!((toast(0, cx).unwrap(), toast(1, cx).unwrap()), first);

    // Dismissed, it's gone on the next frame.
    let close = cx
        .debug_bounds("icon-button:toast-close-0")
        .expect("One's close button");
    cx.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(close.center(), MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(looks(&workbench, cx), [look("Two", 1.)]);
    assert_eq!(toast(0, cx), None);
    assert_eq!(toast(1, cx), Some(first.1));
    assert_eq!(next_frame(Duration::ZERO, cx), 0);
}
