// SPDX-License-Identifier: Apache-2.0

//! A dock opening takes its size at once, the centre beside it laid out at
//! its final bounds on the first frame; only the dock's content arrives,
//! from opacity 0 and 8 px toward the dock's edge to opacity 1 in place,
//! along ease-out cubic over `motion.base` (150 ms) of the test clock.
//! Closing it is instant, dragging its edge follows the pointer 1:1, and
//! focus moves into it at once, keys typed during the fade reaching it.
//! With Reduce Motion it opens in place, asking for no frames. A bottom
//! dock's rail, shown while it was closed, stays in place and at full
//! opacity as it opens, plain, tabbed or split: only what's new arrives.

use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, Modifiers, MouseButton, ParentElement as _, Pixels, Point, Render,
    SharedString, Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
};
use kiln_shell::{
    Dock, DockItem, DockPosition, DockState, DockView as _, PanelId,
    dock::{ARRIVAL_OFFSET, MoveTo, track_centre},
    pane_group::{MIN_PANE_HEIGHT, MIN_PANE_WIDTH},
};
use kiln_ui::{Icon, MOTION_BASE, ease_out_cubic, set_motion};

const PANEL: PanelId = PanelId("panel");
/// A second panel, for a split dock.
const OTHER: PanelId = PanelId("other");
/// The size every dock is built with.
const BUILT: Pixels = px(200.);

/// A panel that takes focus as it shows and keeps the keys it's typed,
/// drawn as `selector`.
struct Panel {
    id: PanelId,
    selector: &'static str,
    focus: FocusHandle,
    keys: Rc<RefCell<Vec<String>>>,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let keys = self.keys.clone();
        let selector = self.selector;
        div()
            .debug_selector(move || selector.into())
            .track_focus(&self.focus)
            .on_key_down(move |event: &KeyDownEvent, _, _| {
                keys.borrow_mut().push(event.keystroke.key.clone());
            })
            .size_full()
    }
}

impl Focusable for Panel {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DockItem for Panel {
    fn id(&self) -> PanelId {
        self.id
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        "Panel".into()
    }

    fn icon(&self, _: &gpui::App) -> Icon {
        Icon::Files
    }

    fn focus_on_show(&self) -> bool {
        true
    }
}

/// A centre with a dock at each side and one below, all hidden.
struct Host {
    docks: Vec<(DockPosition, Entity<Dock>, Entity<Panel>)>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = |position| {
            (self.docks.iter())
                .find(|(at, _, _)| *at == position)
                .map(|(_, dock, _)| dock.clone())
        };
        let centre = div()
            .debug_selector(|| "centre".into())
            .relative()
            .flex_1()
            .min_w(MIN_PANE_WIDTH)
            .h_full()
            .child(track_centre());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h(MIN_PANE_HEIGHT)
                    .w_full()
                    .flex()
                    .children(at(DockPosition::Left))
                    .child(centre)
                    .children(at(DockPosition::Right)),
            )
            .children(at(DockPosition::Bottom))
    }
}

struct Opened<'a> {
    host: Entity<Host>,
    keys: Rc<RefCell<Vec<String>>>,
    cx: &'a mut VisualTestContext,
}

/// What a frame drew of a dock: its column, its title row, its panel, its
/// content's opacity, its rail's button for [`PANEL`], and the centre.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    column: Option<Bounds<Pixels>>,
    title: Option<Bounds<Pixels>>,
    panel: Option<Bounds<Pixels>>,
    opacity: f32,
    rail: Option<Bounds<Pixels>>,
    centre: Bounds<Pixels>,
}

impl Opened<'_> {
    fn dock(&mut self, position: DockPosition) -> Entity<Dock> {
        self.host.read_with(self.cx, |host, _| {
            let (_, dock, _) = (host.docks.iter())
                .find(|(at, _, _)| *at == position)
                .expect("a dock there");
            dock.clone()
        })
    }

    fn panel(&mut self, position: DockPosition) -> Entity<Panel> {
        self.host.read_with(self.cx, |host, _| {
            let (_, _, panel) = (host.docks.iter())
                .find(|(at, _, _)| *at == position)
                .expect("a dock there");
            panel.clone()
        })
    }

    /// Draws a frame without moving the clock.
    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    /// Moves the clock on by `gap` and delivers the next frame: how many
    /// asked for it.
    fn next_frame(&mut self, gap: Duration) -> usize {
        self.cx.executor().advance_clock(gap);
        let asked = self
            .cx
            .update(|window, cx| window.simulate_next_frame(cx));
        self.frame();
        asked
    }

    /// Delivers frames until none is asked for.
    fn settle(&mut self) {
        for _ in 0..40 {
            if self.next_frame(Duration::from_millis(16)) == 0 {
                return;
            }
        }
        panic!("the frames don't settle");
    }

    fn show(&mut self, position: DockPosition) {
        let dock = self.dock(position);
        self.cx.update(|window, cx| {
            dock.update(cx, |dock, cx| assert!(dock.show(PANEL, window, cx)));
        });
        self.frame();
    }

    /// Closes the dock and draws a frame. What the frames before asked of
    /// the next is delivered as it closes, so what the next frame is asked
    /// for is the closed dock's frame's asking.
    fn hide(&mut self, position: DockPosition) {
        let dock = self.dock(position);
        self.cx.update(|window, cx| {
            dock.update(cx, |dock, cx| {
                dock.dock_mut().set_visible(false);
                cx.notify();
            });
            window.simulate_next_frame(cx);
        });
        self.frame();
    }

    fn drawn(&mut self, position: DockPosition) -> Drawn {
        let dock = self.dock(position);
        let (column, title, opacity, rail) = dock.read_with(self.cx, |dock, _| {
            let drawn = dock.dock().drawn();
            (
                drawn.column_bounds(),
                drawn.title_bounds(),
                drawn.content_opacity(),
                drawn.rail_button_bounds(PANEL),
            )
        });
        Drawn {
            column,
            title,
            panel: self.cx.debug_bounds(selector(position)),
            opacity,
            rail,
            centre: self.cx.debug_bounds("centre").expect("drawn"),
        }
    }

    fn focused(&mut self, position: DockPosition) -> bool {
        let panel = self.panel(position);
        self.cx
            .update(|window, cx| panel.read(cx).focus.is_focused(window))
    }

    fn handle(&mut self, position: DockPosition) -> Point<Pixels> {
        let dock = self.dock(position);
        let handle = dock.read_with(self.cx, |dock, _| dock.dock().drawn().handle_bounds());
        handle.expect("shown").center()
    }

    fn size(&mut self, position: DockPosition) -> Pixels {
        let dock = self.dock(position);
        dock.read_with(self.cx, |dock, _| dock.dock().current_size())
    }
}

/// The debug selector of the [`PANEL`] in the dock at `position`.
fn selector(position: DockPosition) -> &'static str {
    match position {
        DockPosition::Left => "panel-left",
        DockPosition::Right => "panel-right",
        DockPosition::Bottom => "panel-bottom",
    }
}

/// A window with a hidden dock at each position, drawn, motion on, and
/// Reduce Motion as `reduced` says.
fn open(cx: &mut TestAppContext, reduced: bool) -> Opened<'_> {
    use DockPosition::*;
    open_docks(cx, reduced, &[Left, Right, Bottom], false)
}

/// A window with a hidden dock at each of `positions`, tabbed or not,
/// drawn, motion on, and Reduce Motion as `reduced` says. A tabbed dock
/// also holds [`OTHER`], drawn as `other`.
fn open_docks<'a>(
    cx: &'a mut TestAppContext,
    reduced: bool,
    positions: &[DockPosition],
    tabs: bool,
) -> Opened<'a> {
    cx.update(|cx| {
        set_motion(true, cx);
        cx.set_reduce_motion(reduced);
    });
    let keys = Rc::new(RefCell::new(Vec::new()));
    let typed = keys.clone();
    let positions = positions.to_vec();
    let (host, cx) = cx.add_window_view(move |_, cx| {
        let panel = |id, selector, cx: &mut Context<Host>| {
            cx.new(|cx| Panel {
                id,
                selector,
                focus: cx.focus_handle(),
                keys: typed.clone(),
            })
        };
        let docks = (positions.into_iter())
            .map(|position| {
                let shown = panel(PANEL, selector(position), cx);
                let other = tabs.then(|| panel(OTHER, "other", cx));
                let dock = cx.new(|cx| {
                    let mut state = DockState::new(position).size(BUILT);
                    if tabs {
                        state = state.with_tabs();
                    }
                    state.set_visible(false);
                    let mut dock = Dock::with_state(state);
                    dock.add_panel(shown.clone(), cx);
                    if let Some(other) = other {
                        dock.add_panel(other, cx);
                    }
                    dock
                });
                (position, dock, shown)
            })
            .collect();
        Host { docks }
    });
    let mut opened = Opened { host, keys, cx };
    opened.frame();
    opened.settle();
    opened
}

/// `bounds` moved `by` toward `position`'s edge of the window.
fn toward_edge(bounds: Bounds<Pixels>, position: DockPosition, by: Pixels) -> Bounds<Pixels> {
    let offset = match position {
        DockPosition::Left => point(-by, px(0.)),
        DockPosition::Right => point(by, px(0.)),
        DockPosition::Bottom => point(px(0.), by),
    };
    Bounds {
        origin: bounds.origin + offset,
        size: bounds.size,
    }
}

#[gpui::test]
fn an_opened_dock_is_laid_out_at_once_and_its_content_arrives(cx: &mut TestAppContext) {
    use DockPosition::*;
    let mut s = open(cx, false);
    for position in [Left, Right, Bottom] {
        // Where it all ends up: opened, settled, then closed again.
        s.show(position);
        s.settle();
        let end = s.drawn(position);
        assert_eq!(end.opacity, 1., "{position:?}");
        let along = match position {
            Bottom => end.column.unwrap().size.height,
            Left | Right => end.column.unwrap().size.width,
        };
        assert_eq!(along, BUILT, "{position:?}");
        s.hide(position);
        s.settle();

        // The first frame: the column and the centre in their places, the
        // content at opacity 0, 8 px toward the edge.
        s.show(position);
        let first = s.drawn(position);
        assert_eq!(first.column, end.column, "{position:?}");
        assert_eq!(first.centre, end.centre, "{position:?}");
        assert_eq!(first.opacity, 0., "{position:?}");
        assert_eq!(ARRIVAL_OFFSET, px(8.));
        let (title, panel) = (end.title.expect("a title row"), end.panel.expect("drawn"));
        assert_eq!(
            first.panel,
            Some(toward_edge(panel, position, ARRIVAL_OFFSET)),
            "{position:?}"
        );
        // A side dock's title row arrives with it; a bottom dock's holds the
        // rail, there before it opened, so stays and only its heading
        // arrives.
        let title_away = match position {
            Bottom => px(0.),
            Left | Right => ARRIVAL_OFFSET,
        };
        assert_eq!(
            first.title,
            Some(toward_edge(title, position, title_away)),
            "{position:?}"
        );

        // Half way through motion.base: along ease-out cubic, 0.875 of
        // the way, so 1 px out.
        assert!(s.next_frame(MOTION_BASE / 2) > 0, "{position:?}");
        let half = s.drawn(position);
        assert_eq!(ease_out_cubic(0.5), 0.875);
        assert_eq!(half.opacity, 0.875, "{position:?}");
        assert_eq!(
            half.panel,
            Some(toward_edge(panel, position, px(1.))),
            "{position:?}"
        );
        assert_eq!((half.column, half.centre), (end.column, end.centre));

        // At 150 ms, in place, and nothing more is asked for.
        assert!(s.next_frame(MOTION_BASE / 2) > 0, "{position:?}");
        assert_eq!(s.drawn(position), end, "{position:?}");
        assert_eq!(s.next_frame(Duration::from_millis(16)), 0, "{position:?}");
        s.hide(position);
        s.settle();
    }
}

#[gpui::test]
fn closing_is_instant_a_drag_follows_the_pointer_and_focus_moves_in_at_once(
    cx: &mut TestAppContext,
) {
    use DockPosition::*;
    let mut s = open(cx, false);
    let hidden = s.drawn(Left);
    assert_eq!(hidden.column, None);

    // Focus is in the panel on the first frame, and keys typed while its
    // content fades in reach it.
    s.show(Left);
    assert!(s.focused(Left));
    assert_eq!(s.drawn(Left).opacity, 0.);
    s.cx.simulate_keystrokes("a b");
    assert_eq!(*s.keys.borrow(), ["a", "b"]);
    s.next_frame(Duration::from_millis(30));
    s.cx.simulate_keystrokes("c");
    assert_eq!(*s.keys.borrow(), ["a", "b", "c"]);
    let fading = s.drawn(Left).opacity;
    assert!(0. < fading && fading < 1., "{fading}");

    // The edge's drag, mid-fade, follows the pointer 1:1, frame by frame.
    let at = s.handle(Left);
    let none = Modifiers::none();
    s.cx.simulate_mouse_down(at, MouseButton::Left, none);
    // Past the drag's threshold first.
    s.cx
        .simulate_mouse_move(at + point(px(3.), px(3.)), MouseButton::Left, none);
    for by in [px(23.), px(60.), px(41.)] {
        s.cx
            .simulate_mouse_move(at + point(by, px(0.)), MouseButton::Left, none);
        s.frame();
        assert_eq!(s.size(Left), BUILT + by);
        let column = s.drawn(Left).column.expect("shown");
        assert_eq!(column.size.width, BUILT + by);
    }
    s.cx
        .simulate_mouse_up(at + point(px(41.), px(0.)), MouseButton::Left, none);
    s.frame();

    // Closed mid-fade, it's gone on the next frame, the centre with its
    // room back, and asks for no more.
    assert!(s.drawn(Left).opacity < 1.);
    s.hide(Left);
    let closed = s.drawn(Left);
    assert_eq!(closed.column, None);
    assert_eq!(closed.centre, hidden.centre);
    assert_eq!(closed.opacity, 1.);
    assert_eq!(s.next_frame(Duration::from_millis(16)), 0);

    // At the bottom too.
    s.show(Bottom);
    assert!(s.focused(Bottom));
    s.hide(Bottom);
    assert_eq!(s.drawn(Bottom).column, None);
    assert_eq!(s.drawn(Bottom).centre, hidden.centre);
    assert_eq!(s.next_frame(Duration::from_millis(16)), 0);
}

#[gpui::test]
fn with_reduce_motion_a_dock_opens_in_place_asking_for_no_frames(cx: &mut TestAppContext) {
    use DockPosition::*;
    let mut s = open(cx, true);
    for position in [Left, Right, Bottom] {
        s.show(position);
        let first = s.drawn(position);
        assert_eq!(first.opacity, 1., "{position:?}");
        assert_eq!(s.next_frame(Duration::ZERO), 0, "{position:?}");
        // As it is once the clock has moved on.
        s.cx.executor().advance_clock(MOTION_BASE * 2);
        s.frame();
        assert_eq!(s.drawn(position), first, "{position:?}");
        s.hide(position);
    }
}

/// How a bottom dock is built and opened, for
/// [`opening_a_bottom_dock_keeps_its_rail_and_brings_in_only_the_new`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bottom {
    /// One panel under a title row the rail leads.
    Plain,
    /// Tabs the rail leads.
    Tabbed,
    /// Two groups, the rail leading the first one's tabs.
    Split,
}

#[gpui::test]
fn opening_a_bottom_dock_keeps_its_rail_and_brings_in_only_the_new(cx: &mut TestAppContext) {
    for kind in [Bottom::Plain, Bottom::Tabbed, Bottom::Split] {
        let mut s = open_docks(cx, false, &[DockPosition::Bottom], kind != Bottom::Plain);
        // Closed, its rail is drawn.
        let closed = s.drawn(DockPosition::Bottom);
        assert!(closed.rail.is_some(), "{kind:?}");
        assert_eq!(closed.column, None, "{kind:?}");

        // Where it all ends up: opened (split), settled, then closed again.
        s.show(DockPosition::Bottom);
        if kind == Bottom::Split {
            let dock = s.dock(DockPosition::Bottom);
            s.cx.update(|_, cx| {
                dock.update(cx, |dock, cx| {
                    assert!(dock.dock_mut().move_panel(OTHER, MoveTo::After(0)));
                    cx.notify();
                });
            });
            s.frame();
        }
        s.settle();
        let end = s.drawn(DockPosition::Bottom);
        let end_other = s.cx.debug_bounds("other");
        assert_eq!(end.opacity, 1., "{kind:?}");
        assert_eq!(kind == Bottom::Split, end_other.is_some(), "{kind:?}");
        s.hide(DockPosition::Bottom);
        s.settle();

        // The first frame: the rail where it ends up, as the title row it
        // leads; the panels on their way in, 8 px down, at opacity 0.
        s.show(DockPosition::Bottom);
        let first = s.drawn(DockPosition::Bottom);
        assert_eq!(first.opacity, 0., "{kind:?}");
        assert_eq!(first.rail, end.rail, "{kind:?}");
        let down = |bounds: Option<Bounds<Pixels>>, by| {
            bounds.map(|bounds| toward_edge(bounds, DockPosition::Bottom, by))
        };
        assert_eq!(first.panel, down(end.panel, ARRIVAL_OFFSET), "{kind:?}");
        assert_eq!(
            s.cx.debug_bounds("other"),
            down(end_other, ARRIVAL_OFFSET),
            "{kind:?}"
        );
        if kind != Bottom::Split {
            assert_eq!(first.title, end.title, "{kind:?}: the row the rail leads");
        }

        // Half way, the same: the rail still, the panels 1 px out.
        s.next_frame(MOTION_BASE / 2);
        let half = s.drawn(DockPosition::Bottom);
        assert_eq!(half.rail, end.rail, "{kind:?}");
        assert_eq!(half.panel, down(end.panel, px(1.)), "{kind:?}");
        assert_eq!(s.cx.debug_bounds("other"), down(end_other, px(1.)), "{kind:?}");

        s.next_frame(MOTION_BASE / 2);
        assert_eq!(s.drawn(DockPosition::Bottom), end, "{kind:?}");
    }
}
