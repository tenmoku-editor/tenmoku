// SPDX-License-Identifier: Apache-2.0

//! The unified title bar an app draws itself on macOS, where the window's
//! content runs under a transparent title bar (see
//! [`kiln_platform::window_options`]): the traffic lights inline, then the
//! app's left items, or else the title centred clear of the lights; the
//! app's right items at the far end; and the window draggable from the
//! bar's empty space.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
};
use kiln_platform::window_options::{TITLE_BAR_HEIGHT, TRAFFIC_LIGHT_INSET};
use kiln_ui::ActiveTheme as _;

use crate::window_frame::{WindowRequest, request};

/// What the bar draws in one of its slots, built afresh each time it
/// renders.
pub type TitleBarSlot = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// The app's items in the bar: `left` right after the traffic lights, in
/// place of the centred title, and `right` at the bar's far end, with
/// `right_yields` right before it. A press on any slot is the items' own:
/// it neither moves nor zooms the window.
///
/// In a bar too narrow for them all, `right_yields` gives way first, down
/// to nothing (an item of its that shrinks ending its label in an
/// ellipsis, and what still doesn't fit clipped, with room for a focus
/// ring), then the left items, clipped at the gap; the right items never
/// do.
#[derive(Clone, Default)]
pub struct TitleBarItems {
    pub left: Option<TitleBarSlot>,
    pub right_yields: Option<TitleBarSlot>,
    pub right: Option<TitleBarSlot>,
}

impl TitleBarItems {
    pub fn is_empty(&self) -> bool {
        self.left.is_none() && self.right_yields.is_none() && self.right.is_none()
    }
}

/// How much faster `right_yields` gives way than the left items: so much
/// that they keep their width, to a fraction of a pixel, until it's gone.
const YIELDS_FIRST: f32 = 1_000_000.;

/// Room around `right_yields` for a focus ring (2 px, 1 px out, around a
/// 1 px border) that its clip would cut: padding it takes back with as
/// much negative margin, so it moves nothing, and its least width, so
/// that at nothing it doesn't pull the right items over the left ones.
const RING_ROOM: gpui::Pixels = px(4.);

/// What the bar is drawn on in place of `surface.chrome`: `fill`, with a
/// 1 px line of `edge` inside the bar along its bottom, over its items.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TitleBarGround {
    pub fill: Hsla,
    pub edge: Hsla,
}

/// The bar's ground as it is now, if it has one: read each time the bar
/// renders, so it follows a theme change.
pub type TitleBarGroundFn = Rc<dyn Fn(&App) -> Option<TitleBarGround>>;

/// Right of the right items, the same gap as the lights keep from the
/// window's left edge, less the items' own padding.
const RIGHT_PAD: gpui::Pixels = px(8.);

/// The bar, titled `title`, on `surface.chrome`, with no line under it: the
/// row below (a tab strip) carries on the same band; or on a ground of its
/// own ([`TitleBar::ground`]). A press on it moves the window, and a double
/// click does what the platform's title bar does. In tests the ground's
/// edge has the bounds of the debug selector `title-bar-edge`.
#[derive(IntoElement)]
pub struct TitleBar {
    title: SharedString,
    items: TitleBarItems,
    ground: Option<TitleBarGround>,
}

impl TitleBar {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            items: TitleBarItems::default(),
            ground: None,
        }
    }

    /// Draws the bar on `ground`, or on `surface.chrome` with none.
    pub fn ground(mut self, ground: Option<TitleBarGround>) -> Self {
        self.ground = ground;
        self
    }

    /// The app's items: see [`TitleBarItems`].
    pub fn items(mut self, items: TitleBarItems) -> Self {
        self.items = items;
        self
    }
}

/// `slot`'s items, in a box a press stays in.
fn slot(name: &'static str, slot: &TitleBarSlot, window: &mut Window, cx: &mut App) -> Div {
    div()
        .debug_selector(move || name.into())
        .flex_none()
        .flex()
        .items_center()
        .h_full()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(slot(window, cx))
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let fill = self
            .ground
            .map_or(colors.surface.chrome, |ground| ground.fill);
        // Inside the bar's height, over its items, so it moves none of them.
        let edge = self.ground.map(|ground| {
            div()
                .debug_selector(|| "title-bar-edge".into())
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(1.))
                .bg(ground.edge)
        });
        let bar = div()
            .id("title-bar")
            .debug_selector(|| "title-bar".into())
            .flex_none()
            .w_full()
            .h(TITLE_BAR_HEIGHT)
            .flex()
            .relative()
            .items_center()
            .bg(fill)
            .text_color(colors.text.primary)
            .on_mouse_down(MouseButton::Left, |event, window, cx| {
                let ask = match event.click_count {
                    1 => WindowRequest::Move,
                    2 => WindowRequest::TitlebarDoubleClick,
                    _ => return,
                };
                request(ask, window, cx);
            });
        let title = div()
            .debug_selector(|| "title-bar-label".into())
            .min_w_0()
            .truncate()
            .child(self.title);
        let TitleBarItems {
            left,
            right_yields,
            right,
        } = self.items;
        // Built in order, left to right, as an app may record what it drew.
        let left = left.map(|left| slot("title-bar-left", &left, window, cx));
        let yields = right_yields.map(|yields| {
            slot("title-bar-right-yields", &yields, window, cx)
                .flex_shrink(YIELDS_FIRST)
                .min_w(RING_ROOM * 2.)
                .overflow_hidden()
                .px(RING_ROOM)
                .mx(-RING_ROOM)
        });
        let right = right.map(|right| slot("title-bar-right", &right, window, cx));
        let Some(left) = left else {
            // The title, centred clear of the lights on both sides; any
            // right items sit over its right margin.
            let right = (yields.is_some() || right.is_some()).then(|| {
                div()
                    .absolute()
                    .top_0()
                    .right(RIGHT_PAD)
                    .h_full()
                    .flex()
                    .children(yields)
                    .children(right)
            });
            return bar
                .px(TRAFFIC_LIGHT_INSET)
                .justify_center()
                .child(title)
                .children(right)
                .children(edge);
        };
        bar.pl(TRAFFIC_LIGHT_INSET)
            .pr(RIGHT_PAD)
            // A long left item gives way, clipped at the gap, once
            // `right_yields` has.
            .child(left.flex_shrink(1.).min_w_0().overflow_hidden())
            .child(div().flex_1().min_w_0())
            .children(yields)
            .children(right)
            .children(edge)
    }
}
