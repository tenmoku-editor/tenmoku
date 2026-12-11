//! A host's glyphs in the breakpoint lane, left of the line numbers:
//! [`EditorView::set_lane_glyphs`]. A Run glyph for an HTTP request, a
//! named bookmark's ribbon: one per row, as many rows as the host likes,
//! where [`EditorView::set_gutter_glyph`] holds one glyph per editor.
//!
//! - **Rows** are buffer rows of the text at the glyphs' version, anchored
//!   at each row's start with [`Bias::Right`] as the breakpoint marks are
//!   ([`super::breakpoints`]), so they follow edits until the host sets
//!   them again. Two on one row show the first.
//! - **Drawing.** Centred in the lane and sized as a breakpoint's dot
//!   ([`breakpoint_slot`]), painted as paths beside the debugger's glyphs.
//!   A breakpoint or a frame arrow on the same row draws instead.
//! - **Pointer.** With an `on_click`, a plain left click on a glyph drawn
//!   in the lane calls it with the glyph's index and row, and does nothing
//!   else: no breakpoint toggles and the carets stay. The press waits for
//!   its release as a breakpoint's does, so a drag from it still selects.
//!   Without one, the lane behaves as it does on a row with no glyph. The
//!   pointer is a hand over a clickable glyph, and after a rest its tooltip
//!   is the glyph's label.
//! - **Assistive technology.** Each glyph drawn is a node named by its
//!   label, as the lens items are ([`super::lens_targets`]): a
//!   [`fe_ui::Role::Button`] whose Click calls `on_click` when there is
//!   one, else a [`fe_ui::Role::Label`].
//! - Without a gutter ([`EditorView::set_gutter`]) nothing here draws or
//!   is clicked.

use std::rc::Rc;

use fe_buffer::{Anchor, Bias, Version};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AccessibleAction, AnyElement, App, AvailableSpace, Bounds, Context, ElementId,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, size,
};

use super::breakpoints::breakpoint_slot;
use crate::{EditorView, element::FrameLayout};

/// A glyph the host draws in the breakpoint lane on one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneGlyph {
    /// The buffer row, from 0, in the text at the glyphs' version.
    pub row: u32,
    pub kind: LaneGlyphKind,
    /// What it is or does, as its tooltip and its accessible name.
    pub label: SharedString,
}

/// Which glyph.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LaneGlyphKind {
    /// A right-pointing filled triangle.
    Run,
    /// A filled square.
    Stop,
    /// A ribbon: a rectangle with a notch cut from its foot.
    Bookmark,
}

/// What a click on a lane glyph calls: with the glyph's index in the list
/// the host set and its buffer row now.
pub type LaneGlyphClick = Rc<dyn Fn(usize, u32, &mut Window, &mut App)>;

/// The host's glyphs and what the last frame laid out of them.
#[derive(Default)]
pub(crate) struct LaneGlyphs {
    /// Each glyph, anchored at its row's start, in the host's order.
    glyphs: Vec<(Anchor, LaneGlyph)>,
    on_click: Option<LaneGlyphClick>,
    /// The glyphs the last frame drew, in window coordinates.
    pub(crate) targets: Vec<LaneGlyphTarget>,
}

/// A glyph the last frame drew.
#[derive(Clone, Debug)]
pub(crate) struct LaneGlyphTarget {
    /// Its index in the host's list.
    pub(crate) index: usize,
    /// It, on its row as edits have moved it.
    pub(crate) glyph: LaneGlyph,
    /// Where it's painted: a breakpoint's slot.
    pub(crate) slot: Bounds<Pixels>,
    /// Where a click and the pointer's rest find it: the lane across its
    /// row's first display row.
    pub(crate) cell: Bounds<Pixels>,
}

impl EditorView {
    /// Shows `glyphs` in the breakpoint lane, replacing any shown: see
    /// [`crate::view::lane_glyphs`]. Their rows are those of the text at
    /// `version`, from which they follow edits; glyphs for another version
    /// than the buffer's show nothing until the host sets them again. A
    /// click on one calls `on_click`, if given, with its index in `glyphs`
    /// and its row.
    pub fn set_lane_glyphs(
        &mut self,
        version: Version,
        glyphs: Vec<LaneGlyph>,
        on_click: Option<LaneGlyphClick>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.model.snapshot();
        let glyphs = match version == snapshot.version() {
            true => glyphs,
            false => Vec::new(),
        };
        let text = self.model.text();
        let last = text.row_count().saturating_sub(1);
        self.lane_glyphs.glyphs = (glyphs.into_iter())
            .map(|glyph| {
                let start = text.row_start(glyph.row.min(last));
                (snapshot.anchor_at(start, Bias::Right), glyph)
            })
            .collect();
        self.lane_glyphs.on_click = on_click;
        // A press on a glyph waits for its release: not on these.
        self.drop_lane_glyph_press();
        cx.notify();
    }

    /// The glyphs, in the order the host set them, each on its row as
    /// edits have moved it.
    pub fn lane_glyphs(&self) -> Vec<LaneGlyph> {
        (self.readable_lane_glyphs())
            .map(|(_, glyph)| glyph)
            .collect()
    }

    /// Each glyph an anchor can still be read for, with its index, on its
    /// row now.
    fn readable_lane_glyphs(&self) -> impl Iterator<Item = (usize, LaneGlyph)> + '_ {
        let snapshot = self.model.snapshot();
        let text = self.model.text();
        let floor = snapshot.oldest_version();
        // An anchor the log was compacted past can't be read: its glyph
        // goes until the host sets them again.
        (self.lane_glyphs.glyphs.iter().enumerate())
            .filter(move |(_, (anchor, _))| anchor.version() >= floor)
            .map(move |(index, (anchor, glyph))| {
                let row = text.offset_to_point(snapshot.resolve(anchor)).row;
                (
                    index,
                    LaneGlyph {
                        row,
                        ..glyph.clone()
                    },
                )
            })
    }

    /// The glyphs to show, by row, each with its index: the first on each
    /// row.
    pub(crate) fn shown_lane_glyphs(&self) -> Vec<(usize, LaneGlyph)> {
        let mut glyphs: Vec<(usize, LaneGlyph)> = self.readable_lane_glyphs().collect();
        // Stable: the first set on a row stays first.
        glyphs.sort_by_key(|(_, glyph)| glyph.row);
        glyphs.dedup_by_key(|(_, glyph)| glyph.row);
        glyphs
    }

    /// The clickable glyph the last frame drew at window `position`: its
    /// index and row. None without `on_click` or a gutter.
    pub(crate) fn lane_glyph_at(&self, position: Point<Pixels>) -> Option<(usize, u32)> {
        if !self.gutter || self.lane_glyphs.on_click.is_none() {
            return None;
        }
        (self.lane_glyphs.targets.iter())
            .find(|target| target.cell.contains(&position))
            .map(|target| (target.index, target.glyph.row))
    }

    /// Calls the host's `on_click` for glyph `index` on `row`, once the
    /// view is done with the event: the host may update the view.
    pub(crate) fn click_lane_glyph(
        &mut self,
        index: usize,
        row: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(on_click) = self.lane_glyphs.on_click.clone().filter(|_| self.gutter) else {
            return;
        };
        window.defer(cx, move |window, cx| on_click(index, row, window, cx));
    }

    /// The id of the accessibility node over glyph `index` (from 0, in
    /// the host's list).
    #[doc(hidden)]
    pub fn lane_glyph_id(index: usize) -> ElementId {
        ElementId::NamedInteger("lane-glyph".into(), index as u64)
    }

    /// The glyphs the last frame drew, each a node named by its label,
    /// with its tooltip and, when clickable, the pointing hand.
    pub(crate) fn layout_lane_glyph_targets(
        &mut self,
        this: WeakEntity<Self>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let targets = &self.lane_glyphs.targets;
        let first = targets.first()?;
        let mut area = first.cell;
        for target in targets {
            area = area.union(&target.cell);
        }
        let clickable = self.lane_glyphs.on_click.is_some();
        let mut children = Vec::with_capacity(targets.len());
        for target in targets {
            let (index, row, cell) = (target.index, target.glyph.row, target.cell);
            let label = target.glyph.label.clone();
            let node = div()
                .id(Self::lane_glyph_id(index))
                .absolute()
                .left(cell.left() - area.left())
                .top(cell.top() - area.top())
                .w(cell.size.width)
                .h(cell.size.height)
                .when(clickable, |node| node.cursor_pointer())
                .tooltip({
                    let label = label.clone();
                    move |window, cx| fe_ui::tooltip_text(label.clone())(window, cx)
                });
            // The pointer's clicks go through the editor
            // ([`EditorView::press_breakpoint`]); a screen reader's here.
            let node = match clickable {
                true => {
                    let this = this.clone();
                    let node = fe_ui::on_action(
                        node,
                        window,
                        cx,
                        AccessibleAction::Click,
                        move |_, window, cx| {
                            (this.update(cx, |view, cx| {
                                view.click_lane_glyph(index, row, window, cx)
                            }))
                            .ok();
                        },
                    );
                    fe_ui::node(node, window, cx, fe_ui::Role::Button, label)
                }
                false => fe_ui::node(node, window, cx, fe_ui::Role::Label, label),
            };
            children.push(node);
        }
        let mut element = div()
            .w(area.size.width)
            .h(area.size.height)
            .children(children)
            .into_any_element();
        let space = size(
            AvailableSpace::Definite(area.size.width),
            AvailableSpace::Definite(area.size.height),
        );
        element.layout_as_root(space, window, cx);
        element.prepaint_at(area.origin, window, cx);
        Some(element)
    }
}

/// The glyphs to draw in `layout`'s frame, in window coordinates: on each
/// shown buffer row's first display row, its first glyph, unless a
/// breakpoint or a frame arrow is on the row. None without a gutter.
pub(crate) fn lane_glyph_targets(layout: &FrameLayout, view: &EditorView) -> Vec<LaneGlyphTarget> {
    if !view.gutter {
        return Vec::new();
    }
    let glyphs = view.shown_lane_glyphs();
    if glyphs.is_empty() {
        return Vec::new();
    }
    let marks = view.breakpoint_marks();
    let frame = &layout.frame;
    let text = view.model.text();
    let font_size = f32::from(view.theme.font_size);
    let lane = frame.breakpoint_lane;
    let mut out = Vec::new();
    for row in &frame.rows {
        if row.start != text.row_start(row.buffer_row) {
            continue;
        }
        let Ok(at) = glyphs.binary_search_by_key(&row.buffer_row, |(_, glyph)| glyph.row) else {
            continue;
        };
        // Marks with neither are dropped from `breakpoint_marks`.
        if marks.iter().any(|mark| mark.row == row.buffer_row) {
            continue;
        }
        let (index, glyph) = glyphs[at].clone();
        let top = frame.row_top(row.row);
        let cell = fe_display::layout::Rect {
            x: lane.x,
            y: top,
            width: lane.width,
            height: frame.line_height,
        };
        out.push(LaneGlyphTarget {
            index,
            glyph,
            slot: layout.bounds(breakpoint_slot(lane, top, frame.line_height, font_size)),
            cell: layout.bounds(cell),
        });
    }
    out
}
