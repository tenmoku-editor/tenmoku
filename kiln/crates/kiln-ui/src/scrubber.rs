// SPDX-License-Identifier: Apache-2.0

//! [`Scrubber`]: a strip of marks, such as a file's points in time, with a
//! handle on the selected one that a drag or the keys move between them.

use std::{cell::Cell, rc::Rc};

use gpui::{
    App, Bounds, ElementId, FocusHandle, FontWeight, HitboxBehavior, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, accesskit, canvas, div, prelude::FluentBuilder as _, px, relative, svg,
};

use crate::{
    ActiveTheme as _, Icon, NavKey, States, Tokens, UI_SMALL,
    controls::{Control, key_focus, with_key_focus},
    nav_key, node_with, on_action, radius,
};

type ChangeHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// A scrubber's height: its marks' band above a [`UI_SMALL`] label row.
pub const SCRUBBER_HEIGHT: Pixels = px(32.);
/// The marks' band, above the label row: each mark's tick, and its icon
/// above that.
const BAND: Pixels = px(18.);
/// How far the first and last marks sit in from the strip's ends.
const INSET: Pixels = px(12.);
/// A mark's tick, and the handle's bar, across.
const TICK_WIDTH: Pixels = px(2.);
const ICON_SIZE: Pixels = px(12.);
/// Between a mark's icon and the top of its tick.
const ICON_GAP: Pixels = px(1.);
const KNOB_SIZE: Pixels = px(10.);
/// How many marks PageUp and PageDown move.
const PAGE: usize = 10;

/// One point on a [`Scrubber`].
#[derive(Clone, Debug)]
pub struct ScrubberMark {
    /// Its look: an index into the scrubber's [`ScrubberStyle`]s.
    pub style: usize,
    /// Its accessible name, and its tooltip's text.
    pub label: SharedString,
    /// A label drawn under the first mark of a run of marks with the same
    /// group, such as a day.
    pub group: Option<SharedString>,
}

/// How a kind of mark is drawn: a vertical tick `height` tall in `color`
/// (a token the caller reads from `cx.theme()`), with `icon` above it.
#[derive(Clone, Debug)]
pub struct ScrubberStyle {
    pub icon: Option<Icon>,
    pub color: Hsla,
    pub height: Pixels,
}

/// A horizontal strip of marks spaced evenly across its width, 12 px in
/// from each end, with a 2 px `accent` handle on the selected one.
/// Pressing the strip selects the mark nearest the pointer, and dragging
/// selects each mark it passes, reporting each change to `on_change`
/// once; the selection is the caller's to keep. Hovering a mark shows its
/// label in a [`crate::Tooltip`].
///
/// While focused, `left` and `right` move one mark, `pageup` and
/// `pagedown` ten, and `home` and `end` to the first and last; it shows
/// the controls' focus ring while focused from the keyboard. A screen
/// reader hears it as a slider named `name`, its value the selected
/// mark's label, which its increment and decrement actions step.
///
/// With fewer than two marks it draws the one and ignores input.
#[derive(IntoElement)]
pub struct Scrubber {
    id: ElementId,
    name: SharedString,
    marks: Vec<ScrubberMark>,
    styles: Vec<ScrubberStyle>,
    selected: usize,
    focus: Option<FocusHandle>,
    on_change: Option<ChangeHandler>,
}

impl Scrubber {
    /// `name` names it for a screen reader; `selected` is clamped to the
    /// last mark.
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        marks: Vec<ScrubberMark>,
        styles: Vec<ScrubberStyle>,
        selected: usize,
    ) -> Self {
        let selected = selected.min(marks.len().saturating_sub(1));
        Self {
            id: id.into(),
            name: name.into(),
            marks,
            styles,
            selected,
            focus: None,
            on_change: None,
        }
    }

    /// Called with the index of each mark selected other than the one
    /// already selected.
    pub fn on_change(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// Takes focus through `focus`, the caller's, rather than its own.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

/// The mark a key asks for, from `selected` of `count`: `None` for a key
/// that isn't the scrubber's.
pub(crate) fn mark_for_key(event: &KeyDownEvent, selected: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match nav_key(event, Some(selected), count, PAGE)? {
        NavKey::Left => Some(selected.saturating_sub(1)),
        NavKey::Right => Some((selected + 1).min(last)),
        // `up` and `down` are a list's; the strip is horizontal.
        NavKey::To(ix) if !matches!(event.keystroke.key.as_str(), "up" | "down") => Some(ix),
        _ => None,
    }
}

/// Where mark `ix` of `count` sits across the marks' span, from 0 to 1;
/// a lone mark in the middle.
fn fraction(ix: usize, count: usize) -> f32 {
    match count {
        0 | 1 => 0.5,
        _ => ix as f32 / (count - 1) as f32,
    }
}

/// The marks a drag passes going from mark `from` to mark `to`, in order,
/// `to` last; none if they're the same.
pub(crate) fn marks_crossed(from: usize, to: usize) -> Vec<usize> {
    if to > from {
        (from + 1..=to).collect()
    } else {
        (to..from).rev().collect()
    }
}

/// The mark of `count` nearest `x` on a strip laid out in `bounds`.
pub(crate) fn nearest_mark(bounds: Bounds<Pixels>, x: Pixels, count: usize) -> usize {
    let Some(last) = count.checked_sub(1).filter(|last| *last > 0) else {
        return 0;
    };
    let span = (bounds.size.width - INSET * 2.).max(px(1.));
    let at = (x - bounds.left() - INSET) / span * last as f32;
    (at.round().max(0.) as usize).min(last)
}

impl RenderOnce for Scrubber {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.element(window, cx)
    }
}

impl Scrubber {
    /// The element it renders as.
    pub(crate) fn element(self, window: &mut Window, cx: &mut App) -> Control {
        let c = cx.theme().colors;
        let (selected, count) = (self.selected, self.marks.len());
        let last = count.saturating_sub(1);
        // A lone mark takes no input: there is nowhere to move to.
        let on_change = self.on_change.filter(|_| count > 1);
        let focus = key_focus(Some(self.id.clone()), self.focus, false, window, cx);
        // The mark last reported while a press is held.
        let held = window
            .use_keyed_state(ElementId::from((self.id.clone(), "drag")), cx, |_, _| {
                Rc::new(Cell::new(None::<usize>))
            })
            .read(cx)
            .clone();

        let label = self.marks.get(selected).map(|mark| mark.label.clone());
        let states = States {
            value: label,
            ..States::default()
        };
        let mut strip = node_with(
            div().id(self.id.clone()),
            window,
            cx,
            Role::Slider,
            self.name,
            states,
        )
        .aria_orientation(accesskit::Orientation::Horizontal)
        .aria_numeric_value(selected as f64)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(last as f64)
        .aria_numeric_value_step(1.)
        .relative()
        .w_full()
        .h(SCRUBBER_HEIGHT)
        .flex_none();

        if let Some(on_change) = on_change {
            for (action, to) in [
                (accesskit::Action::Increment, (selected + 1).min(last)),
                (accesskit::Action::Decrement, selected.saturating_sub(1)),
            ] {
                let on_change = on_change.clone();
                strip = on_action(strip, window, cx, action, move |_, window, cx| {
                    if to != selected {
                        on_change(&to, window, cx);
                    }
                });
            }
            let keyed = on_change.clone();
            strip = strip
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let Some(ix) = mark_for_key(event, selected, count) else {
                        return;
                    };
                    cx.stop_propagation();
                    if ix != selected {
                        keyed(&ix, window, cx);
                    }
                })
                .child(pointer(held, selected, count, on_change));
        }

        let marks = marks_span().children(self.marks.iter().enumerate().flat_map(|(ix, mark)| {
            let style = self.styles.get(mark.style);
            let starts_group =
                mark.group.is_some() && (ix == 0 || self.marks[ix - 1].group != mark.group);
            [
                Some(tick(ix, count, style, &c).into_any_element()),
                starts_group
                    .then(|| group_label(ix, count, mark.group.clone(), &c).into_any_element()),
                Some(hover_column(ix, count, mark.label.clone()).into_any_element()),
            ]
            .into_iter()
            .flatten()
        }));
        let strip = strip.child(marks).when(count > 0, |strip| {
            strip.child(marks_span().child(handle(selected, count, &c)))
        });
        Control::new(
            with_key_focus(strip, focus, radius::CONTROL, px(0.), &c),
            false,
        )
    }
}

/// The span the marks are spread across: the strip less its insets.
fn marks_span() -> gpui::Div {
    div().absolute().top_0().bottom_0().left(INSET).right(INSET)
}

/// Where a mark sits in the band, from the strip's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarkLayout {
    pub(crate) tick_top: Pixels,
    pub(crate) tick_height: Pixels,
    /// The icon's top, if the mark has one.
    pub(crate) icon_top: Option<Pixels>,
}

/// A mark's tick, bottom-aligned in the band, `height` tall but cut short
/// to fit with room above for its icon if it has one, so nothing draws
/// outside the band.
pub(crate) fn mark_layout(height: Pixels, has_icon: bool) -> MarkLayout {
    let room = if has_icon {
        BAND - ICON_SIZE - ICON_GAP
    } else {
        BAND
    };
    let tick_height = height.clamp(px(0.), room);
    let tick_top = BAND - tick_height;
    MarkLayout {
        tick_top,
        tick_height,
        icon_top: has_icon.then(|| tick_top - ICON_GAP - ICON_SIZE),
    }
}

/// Mark `ix`'s tick and its icon above it, as [`mark_layout`] places them.
fn tick(ix: usize, count: usize, style: Option<&ScrubberStyle>, c: &Tokens<Hsla>) -> gpui::Div {
    let (color, height, icon) = match style {
        Some(style) => (style.color, style.height, style.icon),
        None => (c.text.muted, px(8.), None),
    };
    let layout = mark_layout(height, icon.is_some());
    div()
        .absolute()
        .left(relative(fraction(ix, count)))
        .ml(-TICK_WIDTH / 2.)
        .top(layout.tick_top)
        .w(TICK_WIDTH)
        .h(layout.tick_height)
        .bg(color)
        .when_some(icon.zip(layout.icon_top), |tick, (icon, top)| {
            tick.child(
                svg()
                    .path(icon.path())
                    .absolute()
                    // From the tick's top.
                    .top(top - layout.tick_top)
                    .left((TICK_WIDTH - ICON_SIZE) / 2.)
                    .size(ICON_SIZE)
                    .text_color(color),
            )
        })
}

/// A group's label, in the label row from mark `ix` on.
fn group_label(
    ix: usize,
    count: usize,
    group: Option<SharedString>,
    c: &Tokens<Hsla>,
) -> gpui::Div {
    div()
        .absolute()
        .left(relative(fraction(ix, count)))
        .top(BAND)
        .whitespace_nowrap()
        .text_size(UI_SMALL.size)
        .line_height(UI_SMALL.line_height)
        .font_weight(FontWeight(f32::from(UI_SMALL.weight)))
        .text_color(c.text.muted)
        .children(group)
}

/// The column around mark `ix`, halfway to its neighbours, that shows its
/// label as a tooltip while hovered.
fn hover_column(ix: usize, count: usize, label: SharedString) -> gpui::Stateful<gpui::Div> {
    let half = match count {
        0 | 1 => 0.5,
        _ => 0.5 / (count - 1) as f32,
    };
    let at = fraction(ix, count);
    let (from, to) = ((at - half).max(0.), (at + half).min(1.));
    div()
        .id(ix)
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(from))
        .w(relative(to - from))
        .tooltip(crate::tooltip_with_shortcut(label, None::<SharedString>))
}

/// The selected mark's handle: a bar the strip's height with a knob atop.
fn handle(selected: usize, count: usize, c: &Tokens<Hsla>) -> gpui::Div {
    let accent = c.accent.base;
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(fraction(selected, count)))
        .ml(-TICK_WIDTH / 2.)
        .w(TICK_WIDTH)
        .bg(accent)
        .child(
            div()
                .absolute()
                .top_0()
                .left((TICK_WIDTH - KNOB_SIZE) / 2.)
                .size(KNOB_SIZE)
                .rounded_full()
                .bg(accent),
        )
}

/// The strip's pointer input, over the whole strip: a press selects the
/// nearest mark and starts a drag, which selects the nearest mark as the
/// pointer moves, each change reported once, until the release. `held`
/// keeps the mark last reported between frames.
fn pointer(
    held: Rc<Cell<Option<usize>>>,
    selected: usize,
    count: usize,
    on_change: ChangeHandler,
) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            let (pressed, moved, released) = (held.clone(), held.clone(), held);
            let on_press = on_change.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble() || event.button != MouseButton::Left {
                    return;
                }
                if !hitbox.is_hovered(window) {
                    return;
                }
                let ix = nearest_mark(bounds, event.position.x, count);
                pressed.set(Some(ix));
                if ix != selected {
                    on_press(&ix, window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                let Some(was) = moved.get() else {
                    return;
                };
                if !event.dragging() {
                    moved.set(None);
                    return;
                }
                let ix = nearest_mark(bounds, event.position.x, count);
                moved.set(Some(ix));
                // A fast drag crosses marks between two moves: each is
                // reported, in the order the pointer passed them.
                for step in marks_crossed(was, ix) {
                    on_change(&step, window, cx);
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                if phase.bubble() {
                    released.set(None);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
