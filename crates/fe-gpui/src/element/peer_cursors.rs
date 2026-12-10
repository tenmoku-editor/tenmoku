//! Other people's cursors ([`crate::view::peer_cursors`]) as a frame draws
//! them, beside the view's own selections and carets:
//!
//! - **Selections**: a fill in the peer's colour at the alpha of the
//!   accent's `subtle` ([`SELECTION_ALPHA`]), under the view's own
//!   selection, in the rects the view's own selections get
//!   ([`fe_display::layout::Frame::selection_rects`]), so they follow wrap,
//!   folds, inlays, bidi and blocks as those do.
//! - **Carets**: a bar in the peer's colour at every head, as wide as the
//!   view's own caret. They never blink, and a head in a fold has none.
//! - **Flag**: the peer's name on a pill in its colour above its primary
//!   caret's row, left edge at the caret, in the UI family at 11 px bold
//!   in the theme's ground, as the git log's avatar initials are set. Below
//!   the row where above would be cut off at the top, and kept inside the
//!   text area across. It shows while [`Peer::flag_shows`], fading in and
//!   out over `motion.base`. A name wider than the text area is cut short
//!   with an ellipsis.
//! - **Hits**: none of them takes a click: a click there acts as it would
//!   without them. The pointer over a peer's caret or flag shows its flag.
//!
//! [`Peer::flag_shows`]: crate::view::peer_cursors::Peer::flag_shows

use fe_buffer::ResolvedSelection;
use fe_display::layout::Rect;
use gpui::{
    App, Bounds, Context, DispatchPhase, Font, FontWeight, Hsla, MouseExitEvent, MouseMoveEvent,
    Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, WeakEntity, Window, fill, point,
    px, size,
};

use crate::{EditorView, element::FrameLayout};

/// The alpha of a peer's selection fill: the design language's
/// `accent.subtle` (`33`).
const SELECTION_ALPHA: f32 = 0x33 as f32 / 255.;

/// The flag's text size: the design language's initials, 11 px bold.
const FLAG_TEXT: f32 = 11.;

/// The flag's room either side of its name.
const FLAG_PAD: f32 = 4.;

/// The flag's height.
const FLAG_HEIGHT: f32 = 16.;

/// How far either side of a peer's caret the pointer is over it.
const CARET_REACH: f32 = 3.;

/// What ends a name cut to fit its flag.
const ELLIPSIS: &str = "…";

/// What a frame draws of the peers, in frame coordinates.
#[derive(Default)]
pub(crate) struct Placed {
    /// Each selection rect, with its peer's id and its fill.
    selections: Vec<(u64, Rect, Hsla)>,
    /// Each caret, with its peer's id and colour.
    carets: Vec<(u64, Rect, Hsla)>,
    flags: Vec<Flag>,
}

/// A peer's flag laid out.
struct Flag {
    id: u64,
    name: SharedString,
    color: Hsla,
    text_color: Hsla,
    font: Font,
    rect: Rect,
    line: ShapedLine,
    opacity: f32,
}

/// Each peer's flag's opacity in the frame being drawn, in the order of the
/// view's peers, starting a fade where one now shows or no longer does.
pub(crate) fn fades(view: &mut EditorView, window: &Window, cx: &App) -> Vec<f32> {
    let now = cx.background_executor().now();
    let hovered = view.peer_cursors.hovered;
    (view.peer_cursors.peers.iter_mut())
        .map(|peer| {
            let shows = peer.flag_shows(now, hovered == Some(peer.cursor.id));
            match peer.fade {
                Some((to, tween)) if to == shows => tween.sample(window, cx).value,
                None if !shows => 0.,
                fade => {
                    let from = fade.map_or(0., |(_, tween)| tween.sample(window, cx).value);
                    let to = if shows { 1. } else { 0. };
                    let tween = fe_ui::Tween::new(from, to, fe_ui::MOTION_BASE, cx);
                    peer.fade = Some((shows, tween));
                    tween.sample(window, cx).value
                }
            }
        })
        .collect()
}

/// Lays the peers out over `layout`'s frame, their flags at `opacities`
/// ([`fades`]).
pub(crate) fn layout(
    layout: &mut FrameLayout,
    view: &EditorView,
    opacities: &[f32],
    em: f32,
    window: &Window,
    cx: &App,
) -> Placed {
    let mut placed = Placed::default();
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let text = frame.text_bounds();
    for (peer, &opacity) in view.peer_cursors.peers.iter().zip(opacities) {
        let cursor = &peer.cursor;
        let selections: Vec<ResolvedSelection> = (cursor.selections.iter())
            .map(|&(anchor, head)| ResolvedSelection {
                range: anchor.min(head)..anchor.max(head),
                reversed: head < anchor,
            })
            .collect();
        let rects = frame.selection_rects(&selections, em, long_rows, glyph_widths);
        let fill = Hsla {
            a: cursor.color.a * SELECTION_ALPHA,
            ..cursor.color
        };
        (placed.selections).extend(rects.selections.iter().map(|&rect| (cursor.id, rect, fill)));
        (placed.carets).extend(
            rects
                .cursors
                .iter()
                .map(|&rect| (cursor.id, rect, cursor.color)),
        );
        if opacity <= 0. || cursor.name.is_empty() {
            continue;
        }
        let Some(caret) = (selections.first())
            .and_then(|primary| frame.caret_bounds(primary.head(), long_rows, glyph_widths))
        else {
            continue;
        };
        let font = Font {
            weight: FontWeight::BOLD,
            ..gpui::font(crate::ui_font_family(cx))
        };
        let text_color = view.theme.background;
        let shape = |name: SharedString| {
            let run = TextRun {
                len: name.len(),
                font: font.clone(),
                color: text_color.opacity(opacity),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            (window.text_system()).shape_line(name, px(FLAG_TEXT), &[run], None)
        };
        // A name wider than the text area is cut to the longest start that
        // fits with an ellipsis after it; with no room for one character,
        // there's no flag.
        let room = text.width - FLAG_PAD * 2.;
        let mut name = cursor.name.clone();
        let mut line = shape(name.clone());
        if f32::from(line.width) > room {
            let ellipsis = f32::from(shape(ELLIPSIS.into()).width);
            let fits = (cursor.name.char_indices())
                .map(|(ix, _)| ix)
                .take_while(|&ix| f32::from(line.x_for_index(ix)) + ellipsis <= room)
                .last();
            let Some(cut) = fits.filter(|&cut| cut > 0) else {
                continue;
            };
            name = format!("{}{ELLIPSIS}", &cursor.name[..cut]).into();
            line = shape(name.clone());
        }
        let width = f32::from(line.width) + FLAG_PAD * 2.;
        // Above the row, or below it where above is cut off.
        let y = match caret.y - FLAG_HEIGHT < 0. {
            true => caret.y + caret.height,
            false => caret.y - FLAG_HEIGHT,
        };
        let x = caret.x.min(text.x + text.width - width).max(text.x);
        placed.flags.push(Flag {
            id: cursor.id,
            name,
            color: cursor.color,
            text_color,
            font,
            rect: Rect {
                x,
                y,
                width,
                height: FLAG_HEIGHT,
            },
            line,
            opacity,
        });
    }
    placed
}

/// Paints the peers' selections, under the view's own.
pub(crate) fn paint_selections(placed: &Placed, layout: &FrameLayout, window: &mut Window) {
    for &(_, rect, color) in &placed.selections {
        window.paint_quad(fill(layout.bounds(rect), color));
    }
}

/// Paints the peers' carets and flags, over the text.
pub(crate) fn paint_carets(
    placed: &Placed,
    layout: &FrameLayout,
    window: &mut Window,
    cx: &mut App,
) {
    for &(_, rect, color) in &placed.carets {
        window.paint_quad(fill(layout.bounds(rect), color));
    }
    for flag in &placed.flags {
        let bounds = layout.bounds(flag.rect);
        let color = flag.color.opacity(flag.opacity);
        window.paint_quad(fill(bounds, color).corner_radii(bounds.size.height / 2.));
        let origin = bounds.origin + point(px(FLAG_PAD), px(0.));
        let width = bounds.size.width - px(FLAG_PAD * 2.);
        (flag.line)
            .paint(
                origin,
                bounds.size.height,
                TextAlign::Left,
                Some(width),
                window,
                cx,
            )
            .ok();
    }
}

/// Keeps the peer whose caret or flag the pointer is over noted, so its
/// flag shows while it's there: as the pointer moves or leaves, and once
/// this frame is the rendered one, as a caret or flag can move under a
/// still pointer, or away from it. Only where the pointer is over the text,
/// uncovered ([`super::pointer_over_text`]), as they're drawn only there.
/// Nothing is listened for with no peer drawn and none hovered.
pub(crate) fn listen(
    view: &WeakEntity<EditorView>,
    placed: &Placed,
    hovered: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if placed.carets.is_empty() && placed.flags.is_empty() && !hovered {
        return;
    }
    let moved = view.clone();
    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            (moved.update(cx, |view, cx| reconcile_hover(view, window, cx))).ok();
        }
    });
    let exited = view.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble {
            (exited.update(cx, |view, cx| view.hover_peer_cursor(None, cx))).ok();
        }
    });
    let view = view.clone();
    window.defer(cx, move |window, cx| {
        (view.update(cx, |view, cx| reconcile_hover(view, window, cx))).ok();
    });
}

/// Notes the peer whose caret or flag the rendered frame has under the
/// pointer, if any.
fn reconcile_hover(view: &mut EditorView, window: &Window, cx: &mut Context<EditorView>) {
    let id = view.layout.as_ref().and_then(|layout| {
        let position = super::pointer_over_text(layout, window, cx)?;
        peer_at(layout, position)
    });
    view.hover_peer_cursor(id, cx);
}

/// The peer whose caret, give or take [`CARET_REACH`], or flag `layout` has
/// at a window position.
fn peer_at(layout: &FrameLayout, position: Point<Pixels>) -> Option<u64> {
    let placed = &layout.peer_cursors;
    let reach = |rect: Rect| {
        let bounds = layout.bounds(rect);
        Bounds::new(
            bounds.origin - point(px(CARET_REACH), px(0.)),
            bounds.size + size(px(CARET_REACH * 2.), px(0.)),
        )
    };
    let carets = (placed.carets.iter()).map(|&(id, rect, _)| (id, reach(rect)));
    let flags = (placed.flags.iter()).map(|flag| (flag.id, layout.bounds(flag.rect)));
    (flags.chain(carets))
        .find(|(_, area)| area.contains(&position))
        .map(|(id, _)| id)
}

/// What the last frame drew of other people's cursors, in window
/// coordinates: for tests outside the crate
/// ([`EditorView::drawn_peer_cursors`]).
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawnPeerCursors {
    /// Each selection rect, with its peer's id and its fill.
    pub selections: Vec<(u64, Bounds<Pixels>, Hsla)>,
    /// Each caret, with its peer's id and colour.
    pub carets: Vec<(u64, Bounds<Pixels>, Hsla)>,
    pub flags: Vec<DrawnPeerFlag>,
}

/// A peer's name flag as drawn.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnPeerFlag {
    pub id: u64,
    pub name: SharedString,
    pub bounds: Bounds<Pixels>,
    /// The pill's colour, the peer's, before the fade.
    pub color: Hsla,
    /// The name's colour, before the fade.
    pub text_color: Hsla,
    pub font_family: SharedString,
    pub font_weight: FontWeight,
    pub font_size: Pixels,
    /// How far it has faded in, from 0 to 1.
    pub opacity: f32,
}

impl EditorView {
    /// What the last frame drew of other people's cursors.
    #[doc(hidden)]
    pub fn drawn_peer_cursors(&self) -> DrawnPeerCursors {
        let Some(layout) = self.layout.as_ref() else {
            return DrawnPeerCursors::default();
        };
        let placed = &layout.peer_cursors;
        let rects = |rects: &[(u64, Rect, Hsla)]| -> Vec<_> {
            (rects.iter())
                .map(|&(id, rect, color)| (id, layout.bounds(rect), color))
                .collect()
        };
        DrawnPeerCursors {
            selections: rects(&placed.selections),
            carets: rects(&placed.carets),
            flags: (placed.flags.iter())
                .map(|flag| DrawnPeerFlag {
                    id: flag.id,
                    name: flag.name.clone(),
                    bounds: layout.bounds(flag.rect),
                    color: flag.color,
                    text_color: flag.text_color,
                    font_family: flag.font.family.clone(),
                    font_weight: flag.font.weight,
                    font_size: px(FLAG_TEXT),
                    opacity: flag.opacity,
                })
                .collect(),
        }
    }

    /// The rects the last frame laid out for the view's own selections, in
    /// window coordinates, as the peers' are laid out.
    #[doc(hidden)]
    pub fn drawn_selections(&self) -> Vec<Bounds<Pixels>> {
        let Some(layout) = self.layout.as_ref() else {
            return Vec::new();
        };
        (layout.frame.selections.iter())
            .map(|&rect| layout.bounds(rect))
            .collect()
    }
}
