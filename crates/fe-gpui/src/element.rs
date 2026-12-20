use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    mem,
    ops::Range,
    ops::RangeInclusive,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_buffer::Text;
use fe_display::{
    BlockMap, CharWidth, DisplayMap, LongRows, MAX_CLUSTER_BYTES,
    layout::{
        self, Frame, FrameInput, FrameStyles, MeasuredLine, Rect, StyleRun, StyledSpan,
        TextMeasure, Vec2,
    },
};
use fe_editor::{
    decorations::{CoverageMark, DecorationKind},
    diagnostics::{DiagnosticTag, Severity},
};
use fe_syntax::{Syntax, SyntaxDriver};
use fe_vim::jump::JumpLabelState;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Context, CursorStyle, DecorationRun, DispatchPhase,
    Element, ElementId, ElementInputHandler, Entity, Font, FontId, FontWeight, Global,
    GlobalElementId, GlyphId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement,
    LayoutId, LineLayout, Modifiers, ModifiersChangedEvent, MouseDownEvent, MouseEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PinchEvent, Pixels, Point,
    ScrollWheelEvent, ShapedRun, SharedString, StrikethroughStyle, Style, TextAlign, TextRun,
    TextSystem, UnderlineStyle, WeakEntity, Window, WindowId, WindowTextSystem, fill, outline,
    point, px, relative, rgb, size,
};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::{
    EditorTheme, EditorView, FrameTiming,
    view::{GlyphKind, GutterGlyph},
    vim::{CaretShape, UNDERLINE_HEIGHT},
};

pub(crate) mod a11y_text;
// Declared here, not in a11y_text.rs, which the a11y_text bench compiles.
#[cfg(test)]
#[path = "element/a11y_text_tests.rs"]
mod a11y_text_tests;
mod annotation_column;
mod bidi;
pub(crate) mod decorations;
use decorations::{Decorations, Layer};

pub(crate) fn decoration_tint_color(
    theme: &EditorTheme,
    tint: fe_editor::decorations::Tint,
) -> Hsla {
    decorations::tint_color(theme, tint)
}
mod ghost_text;
mod host_blocks;
mod indent_guides;
pub(crate) mod minimap;
mod peer_cursors;
#[cfg(test)]
pub(crate) use host_blocks::PaintedBlock;
pub use peer_cursors::{DrawnPeerCursors, DrawnPeerFlag};
mod proposal;
pub use proposal::DrawnProposalHeader;
pub use sticky_scroll::DrawnStickyRow;
mod quick_scope;
mod rulers;
pub(crate) mod sticky_scroll;
mod whitespace;

/// The frame's blocks: the host's and the lens rows ([`host_blocks`]), a
/// host's block before a lens above the same row, so the lens sits on its
/// row and what a host puts after the row before (a notebook cell's
/// output, a diff's filler) stays with that one; the proposals' hunks
/// ([`proposal`]) and the ghost text's lines after its first
/// ([`ghost_text`]).
fn block_map(
    view: &EditorView,
    lenses: &[crate::Lens],
    hunks: &[proposal::Hunk],
    ghost: Option<&ghost_text::Ghost>,
) -> fe_display::BlockMap {
    let ghost = ghost.and_then(|ghost| ghost_text::block(ghost, view));
    let host = host_blocks::blocks(view).chain(host_blocks::lens_blocks(lenses, view));
    fe_display::BlockMap::new((host.chain(proposal::blocks(hunks, view))).chain(ghost))
}

/// A scroll position held on the char first in view through a wrap slice,
/// as [`fe_editor::EditorModel::wrap_pending_at`] holds the view's top: the
/// char, how far down its display row, and how far into a block above it.
#[derive(Clone, Copy)]
struct WrapAnchor {
    offset: usize,
    within: f32,
    in_block: f32,
}

impl WrapAnchor {
    /// The anchor of `y`, in pixels, with the rows and blocks before the
    /// slice.
    fn at(y: f32, line_height: f32, display: &DisplayMap, blocks: &BlockMap) -> Self {
        let screen_top = y / line_height;
        let display_top = blocks.to_display_top(screen_top);
        let in_block = screen_top - blocks.to_screen_top(display_top);
        let top = display_top.max(0.);
        let row = (top as u32).min(display.row_count().saturating_sub(1));
        Self {
            offset: display.row(row).range.start,
            within: top - row as f32,
            in_block,
        }
    }

    /// Where it is in pixels with the rows and blocks after the slice.
    fn place(self, line_height: f32, display: &DisplayMap, blocks: &BlockMap) -> f32 {
        let row = display.row_for_offset(self.offset) as f32 + self.within;
        (blocks.to_screen_top(row) + self.in_block).max(0.) * line_height
    }
}

/// What one frame laid out: kept by the view for hit testing and IME.
pub(crate) struct FrameLayout {
    /// Window position of the editor's top-left corner, which the frame's
    /// coordinates are relative to.
    pub(crate) origin: Point<Pixels>,
    /// How far right of the editor's left edge the frame starts: past a
    /// minimap on the left.
    frame_left: f32,
    pub(crate) frame: Frame<Line>,
    /// The indexes of long rows, kept from frame to frame, and the char
    /// widths they're measured with, for the tab size they're laid out
    /// with.
    pub(crate) long_rows: LongRows,
    pub(crate) glyph_widths: GlyphWidths,
    tab_size: usize,
    /// The buffer version laid out: positions in the frame are offsets in
    /// that text, which a later edit may have shortened.
    pub(crate) version: fe_buffer::Version,
    /// Over the gutter, right of any annotation column, whose hovering shows
    /// the chevrons of folds that are open.
    gutter: Hitbox,
    /// The fold toggle under the pointer as the frame was laid out, and
    /// its fold's rows ([`hovered_fold`]).
    pub(crate) hovered_fold: Option<HoveredFold>,
    /// The agent lane's runs of rows, their tops and bottoms in frame
    /// coordinates, by top and apart: the annotations' agent rows
    /// ([`annotation_column::agent_runs`]) and the dotted decorations'
    /// ([`agent_lane_runs`]).
    agent_runs: Vec<(f32, f32)>,
    /// What the gutter drew, for [`EditorView::drawn_gutter`].
    drawn_gutter: DrawnGutter,
    /// What the language-server annotations and matches drew, for
    /// [`EditorView::drawn_annotations`].
    drawn_annotations: DrawnAnnotations,
    /// Over the fold toggles and markers, which show a pointing hand.
    clickable: Vec<Hitbox>,
    /// Over the text, right of the gutter, where a hover range is found.
    text: Hitbox,
    /// The host's annotation column's rows ([`annotation_column`]).
    annotation_column: annotation_column::Placed,
    /// Over the column, if there is one, whose entries show popovers.
    annotation_hitbox: Option<Hitbox>,
    /// The band of the find's scope to paint ([`find_scope_rects`]).
    find_scope: Vec<Rect>,
    /// The search matches to paint ([`match_rects`]), each with whether it's
    /// the current match.
    matches: Vec<(Rect, bool)>,
    /// Whether a match is current, in view or not ([`current_match`]): then
    /// the others take `find_match_other` ([`match_colors`]).
    match_current: bool,
    /// The previewed search match to paint over them
    /// ([`current_match_rects`]).
    current_match: Vec<Rect>,
    /// The pattern ([`fe_vim::search::Pattern::regex_str`]) and text version
    /// of a frame whose highlighting ran out of time, until either changes.
    highlight_ran_out: Option<(String, fe_buffer::Version)>,
    /// The current match's search ([`current_match`]): what it was asked,
    /// and found, kept from frame to frame while that stays the same.
    current_match_found: Option<(CurrentMatchKey, Option<Range<usize>>)>,
    /// The bracket pair at the caret to outline ([`bracket_rects`]).
    brackets: Vec<Rect>,
    /// A pending vim jump's backdrop and labels ([`jump_layout`]).
    pub(crate) jump: Option<JumpLayout>,
    /// What an input method was composing, and the buffer offset it was
    /// drawn at, as the frame's inlay.
    composition: Option<(usize, String)>,
    /// The decorations the model's providers have for the frame's rows.
    pub(crate) decorations: Decorations,
    /// The indent guides over the frame's rows ([`indent_guides`]).
    pub(crate) indent_guides: Vec<indent_guides::Placed>,
    /// The rulers' lines ([`rulers`]).
    pub(crate) rulers: Vec<Bounds<Pixels>>,
    /// The marks on spaces and tabs ([`whitespace`]).
    pub(crate) whitespace: Vec<whitespace::Mark>,
    /// The underlines under quick-scope's targets ([`quick_scope`]).
    pub(crate) quick_scope: Vec<quick_scope::Mark>,
    /// The host's blocks in view ([`host_blocks`]).
    host_blocks: Vec<host_blocks::Placed>,
    /// The lens rows in view ([`host_blocks::lens_layout`]).
    lens_rows: Vec<host_blocks::PlacedLens>,
    /// The proposals' hunks in view ([`proposal`]).
    pub(crate) proposals: proposal::Layout,
    /// Their new texts, indexed, kept from frame to frame.
    pub(crate) proposal_texts: proposal::Texts,
    /// The ghost text's block rows in view ([`ghost_text`]).
    ghost: ghost_text::Placed,
    /// The hints the frame laid out, shaped small.
    inlay_hints: Vec<crate::inlay_hints::Shown>,
    /// The colour swatches the frame laid out.
    color_swatches: Vec<crate::color_swatches::Shown>,
    /// Other people's cursors ([`peer_cursors`]).
    peer_cursors: peer_cursors::Placed,
    /// The minimap beside the text, if it shows ([`minimap`]).
    pub(crate) minimap: Option<minimap::Placed>,
    /// Sticky scroll's band of pinned headers, if it pins any
    /// ([`sticky_scroll`]).
    pub(crate) sticky_scroll: Option<sticky_scroll::Placed>,
    /// When prepaint started and how long it took, for [`FrameTiming`].
    prepaint_started: Instant,
    prepaint_took: Duration,
}

impl FrameLayout {
    /// How wide a space is, which an empty match or a line break paints.
    #[cfg(test)]
    pub(crate) fn space_width(&mut self) -> Pixels {
        px(self.glyph_widths.char_width(' '))
    }

    pub(crate) fn to_frame(&self, position: Point<Pixels>) -> Vec2 {
        Vec2 {
            x: (position.x - self.origin.x).into(),
            y: (position.y - self.origin.y).into(),
        }
    }

    /// Whether a window position is over the text, not the gutter.
    pub(crate) fn over_text(&self, position: Point<Pixels>, window: &Window) -> bool {
        self.text.is_hovered_at(position, window)
    }

    pub(crate) fn to_window(&self, point: Vec2) -> Point<Pixels> {
        self.origin + gpui::point(px(point.x), px(point.y))
    }

    /// The buffer offset under a window position.
    pub(crate) fn offset_at(&mut self, text: &Text, position: Point<Pixels>) -> usize {
        let position = self.to_frame(position);
        self.frame
            .offset_at(text, position, &mut self.long_rows, &mut self.glyph_widths)
    }

    /// The buffer offset where the grapheme or glyph under a window
    /// position starts, on a row this frame shows: of `e` and a combining
    /// accent, or of a ligature, its first char. `None` past the row's end.
    pub(crate) fn char_at(&self, text: &Text, position: Point<Pixels>) -> Option<usize> {
        let at = self.to_frame(position);
        let frame = &self.frame;
        let row = host_blocks::row_at(frame, at.y)?;
        let line_x = at.x - frame.line_origin(row).x;
        if line_x < 0. {
            return None;
        }
        // The glyph with the last start at or before x: a combining mark
        // drawn over its base is such a glyph.
        let index = row.line.char_index_at(line_x)?;
        let offset = row.shown().start + row.expanded.to_buffer(index, fe_buffer::Bias::Left);
        Some(grapheme_start(text, offset, row.start))
    }

    /// The buffer row and visible column nearest a window
    /// position, read from the shaped row, so a position inside an expanded
    /// tab keeps its column. `None` where the row's text isn't all shaped
    /// from its start, as with a hint or inlay, a long row's slice or a soft
    /// wrapped continuation, or off the frame's rows.
    pub(crate) fn display_column_at(
        &self,
        text: &Text,
        position: Point<Pixels>,
    ) -> Option<(u32, usize)> {
        let at = self.to_frame(position);
        let frame = &self.frame;
        let row = host_blocks::row_at(frame, at.y)?;
        let whole = row.slice.is_none()
            && row.hints.is_empty()
            && row.expanded.inlay_range().is_none()
            && row.start == text.row_start(row.buffer_row);
        let line_x = at.x - frame.line_origin(row).x;
        if !whole || line_x < 0. {
            return None;
        }
        let index = row.line.x_to_boundary(line_x);
        Some((row.buffer_row, row.expanded.visible_column(index)))
    }

    /// The offset a buffer row ends at, if a window position is just past
    /// that end on a row this frame shows, within the width of a space:
    /// where an empty diagnostic at the end is underlined
    /// ([`diagnostic_marks`]).
    pub(crate) fn row_end_at(&mut self, position: Point<Pixels>) -> Option<usize> {
        let at = self.to_frame(position);
        let Self {
            frame,
            long_rows,
            glyph_widths,
            ..
        } = self;
        let row = host_blocks::row_at(frame, at.y)?;
        if !row.last {
            return None;
        }
        let end = frame.view_x(row.x_for_offset(row.end, long_rows, glyph_widths));
        let space = glyph_widths.char_width(' ');
        (end <= at.x && at.x < end + space).then_some(row.end)
    }

    /// The display columns of an unwrapped row the frame shows: from its
    /// horizontal scroll to its right edge, in the width of a space.
    pub(crate) fn view_columns(&self) -> Option<Range<u32>> {
        let space = self.glyph_widths.clone().char_width(' ');
        let frame = &self.frame;
        visible_columns(frame.scroll.x, frame.width - frame.text_left, space)
    }

    /// How many columns, each a space wide, a window position is past the
    /// end of the buffer row [`Self::offset_at`] finds there, to the
    /// nearest; 0 short of the end. Off the frame's rows, or below the last,
    /// that's the row it clamps to, so a box selection's column goes as far
    /// there as on the row.
    pub(crate) fn columns_past_row_end(&mut self, text: &Text, position: Point<Pixels>) -> usize {
        let offset = self.offset_at(text, position);
        let at = self.to_frame(position);
        let Self {
            frame,
            long_rows,
            glyph_widths,
            ..
        } = self;
        let Some(row) = (host_blocks::row_at(frame, at.y))
            .or_else(|| frame.row_containing(offset))
            .filter(|row| row.last)
        else {
            return 0;
        };
        let end = frame.view_x(row.x_for_offset(row.end, long_rows, glyph_widths));
        let space = glyph_widths.char_width(' ');
        if at.x <= end || space <= 0. {
            return 0;
        }
        ((at.x - end) / space).round() as usize
    }

    /// The left and right edges, in window x, of the `columns` spaces of
    /// padding drawn at `offset`, after its hints and swatches and just
    /// before its character, with its row, if the row is on screen.
    fn padding_span(&mut self, offset: usize, columns: u32) -> Option<(u32, Pixels, Pixels)> {
        let Self {
            frame,
            long_rows,
            glyph_widths,
            origin,
            ..
        } = self;
        let row = frame.row_containing(offset)?;
        let right = frame.view_x(row.x_after_hints(offset, long_rows, glyph_widths));
        let left = right - glyph_widths.char_width(' ') * columns as f32;
        Some((row.row, origin.x + px(left), origin.x + px(right)))
    }

    /// Which edge of the `columns` spaces of padding at `offset` a press at
    /// a window position on its row is nearer: none if the press is left
    /// of the padding, on the hints or swatches there.
    pub(crate) fn padding_edge_at(
        &mut self,
        offset: usize,
        columns: u32,
        position: Point<Pixels>,
    ) -> Option<crate::virtual_padding::Edge> {
        use crate::virtual_padding::Edge;
        let (row, left, right) = self.padding_span(offset, columns)?;
        let at = self.to_frame(position);
        if host_blocks::row_at(&self.frame, at.y).map(|under| under.row) != Some(row) {
            return None;
        }
        let x = position.x;
        match x < left {
            true => None,
            false if x - left <= right - x => Some(Edge::Left),
            false => Some(Edge::Right),
        }
    }

    /// The window bounds of a caret at `offset` drawn at `edge` of the
    /// `columns` spaces of padding there, if its row is on screen.
    pub(crate) fn padding_caret(
        &mut self,
        offset: usize,
        columns: u32,
        edge: crate::virtual_padding::Edge,
    ) -> Option<Bounds<Pixels>> {
        let (_, left, right) = self.padding_span(offset, columns)?;
        let caret = self.caret_bounds(offset)?;
        let x = match edge {
            crate::virtual_padding::Edge::Left => left,
            crate::virtual_padding::Edge::Right => right,
        };
        Some(Bounds::new(point(x, caret.origin.y), caret.size))
    }

    /// The window bounds of a caret at `offset`, if its row is on screen.
    pub(crate) fn caret_bounds(&mut self, offset: usize) -> Option<Bounds<Pixels>> {
        let caret = self
            .frame
            .caret_bounds(offset, &mut self.long_rows, &mut self.glyph_widths)?;
        Some(self.bounds(caret))
    }

    /// Whether this frame drew `text` composing at `offset` as its inlay,
    /// so the inlay's geometry is the composition's.
    pub(crate) fn shows_composition(&self, offset: usize, text: &str) -> bool {
        self.frame.inlay.is_some()
            && self
                .composition
                .as_ref()
                .is_some_and(|(at, shown)| *at == offset && shown == text)
    }

    /// The window bounds of `range`, bytes of the inlay's text, if this
    /// frame laid the inlay out.
    pub(crate) fn inlay_bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let inlay = self.frame.inlay?;
        let start = inlay_x(&self.frame, range.start)?;
        let end = inlay_x(&self.frame, range.end)?;
        Some(self.bounds(Rect {
            x: start,
            width: end - start,
            ..inlay
        }))
    }

    /// The byte of the inlay's text nearest a window position on the
    /// inlay's row, from its start to its end, if this frame laid it out.
    /// `None` nearer the text before or after it.
    pub(crate) fn inlay_index_at(&self, position: Point<Pixels>) -> Option<usize> {
        let at = self.to_frame(position);
        let inlay = self.frame.inlay?;
        if !(inlay.y..inlay.y + inlay.height).contains(&at.y) {
            return None;
        }
        let (row, shown) = inlay_row(&self.frame)?;
        let line_x = at.x - self.frame.line_origin(row).x;
        let index = row.line.index_for_x(line_x);
        (line_x >= 0. && (shown.start..=shown.end).contains(&index)).then(|| index - shown.start)
    }

    /// Lets the next frame search again though this one's highlighting ran
    /// out of time.
    pub(crate) fn forget_highlight_ran_out(&mut self) {
        self.highlight_ran_out = None;
    }

    /// Whether the frame's search highlighting ran out of time.
    #[cfg(test)]
    pub(crate) fn highlight_ran_out(&self) -> bool {
        self.highlight_ran_out.is_some()
    }

    pub(crate) fn bounds(&self, rect: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.to_window(Vec2 {
                x: rect.x,
                y: rect.y,
            }),
            size(px(rect.width), px(rect.height)),
        )
    }
}

/// The row the inlay is laid out in, and its columns there.
fn inlay_row(frame: &Frame<Line>) -> Option<(&layout::RowLayout<Line>, Range<usize>)> {
    (frame.rows.iter()).find_map(|row| Some((row, row.expanded.inlay_range()?)))
}

/// Scrolls `frame` `dx` further right than its layout did.
fn shift_frame(frame: &mut Frame<Line>, dx: f32) {
    frame.scroll.x += dx;
    let markers = frame.fold_markers.iter_mut().map(|marker| &mut marker.rect);
    let rects = (frame.selections.iter_mut())
        .chain(&mut frame.cursors)
        .chain(&mut frame.inlay)
        .chain(frame.hints.iter_mut().map(|(_, rect)| rect))
        .chain(markers);
    for rect in rects {
        rect.x -= dx;
    }
}

/// The x, in the frame, of byte `index` of the inlay's text.
fn inlay_x(frame: &Frame<Line>, index: usize) -> Option<f32> {
    let inlay = frame.inlay?;
    let (row, shown) = inlay_row(frame)?;
    let x = |index: usize| row.line.x_for_index(shown.start + index.min(shown.len()));
    Some(inlay.x + x(index) - x(0))
}

/// A row or line number shaped by GPUI in one font run, with its colours
/// applied at paint time.
#[derive(Clone)]
pub(crate) struct Line {
    layout: Arc<LineLayout>,
    decorations: Vec<DecorationRun>,
    /// Of a row with right-to-left text, its graphemes' directions and
    /// places, which carets and hit-testing go by instead of GPUI's maths
    /// ([`bidi`]).
    bidi: Option<Arc<bidi::Bidi>>,
    /// What it draws in a cursive face over `layout`.
    cursive: Option<Arc<CursiveOverlay>>,
}

/// The spans of a row drawn in a cursive face ([`Faces::with_cursive`]),
/// each shaped alone at the cursive face's size and drawn over the row's
/// layout where that puts it, in place of the layout's own glyphs for it.
struct CursiveOverlay {
    /// The row's layout with the glyphs of its cursive spans blank
    /// ([`blanked`]), which is painted in its place.
    blanked: Arc<LineLayout>,
    spans: Vec<CursiveSpan>,
}

/// A span of a row shaped in a cursive face.
struct CursiveSpan {
    /// Where it's drawn, from the row's start: the left edge of where the
    /// row's layout puts its bytes.
    x: Pixels,
    layout: Arc<LineLayout>,
    /// Its colours, with no lines: the row's layout draws those.
    decorations: Vec<DecorationRun>,
}

impl Line {
    /// `text` as GPUI shaped it, coloured by `decorations`.
    #[cfg(test)]
    pub(crate) fn new(
        text: &str,
        layout: Arc<LineLayout>,
        decorations: Vec<DecorationRun>,
    ) -> Self {
        Self::with_advances(text, layout, decorations, |_, _| None)
    }

    /// As [`Self::new`], with a char's advance in a font from the text
    /// system, which tells a base from a mark sharing its glyph index.
    pub(crate) fn with_advances(
        text: &str,
        layout: Arc<LineLayout>,
        decorations: Vec<DecorationRun>,
        advance: impl Fn(FontId, char) -> Option<f32>,
    ) -> Self {
        Self {
            bidi: bidi::Bidi::with_advances(text, &layout, advance).map(Arc::new),
            layout,
            decorations,
            cursive: None,
        }
    }

    /// This line, of `text` over `runs`, with each of the `cursive` spans
    /// (its bytes, face and size) shaped alone by `text_system` and drawn
    /// over it.
    fn with_cursive(
        self,
        text: &str,
        runs: &[StyleRun<SpanStyle>],
        cursive: Vec<(Range<usize>, Font, Pixels)>,
        text_system: &WindowTextSystem,
    ) -> Self {
        let ranges: Vec<Range<usize>> = cursive.iter().map(|(range, ..)| range.clone()).collect();
        // The space of the first cursive face, which draws nothing.
        let blank = cursive.first().and_then(|(_, font, size)| {
            let space = text_system.layout_line(" ", *size, &[whole_run(font, 1)], None);
            let run = space.runs.first()?;
            Some((run.font_id, run.glyphs.first()?.id))
        });
        let spans = (cursive.into_iter())
            .flat_map(|(range, font, size)| {
                self.visual_parts(text, range)
                    .into_iter()
                    .map(move |(range, x)| (range, x, font.clone(), size))
            })
            .filter_map(|(range, x, font, size)| {
                let part = text.get(range.clone())?;
                let whole = [whole_run(&font, part.len())];
                let mut decorations = colour_runs(&runs_within(runs, &range));
                for run in &mut decorations {
                    run.strikethrough = None;
                }
                Some(CursiveSpan {
                    x: px(x),
                    layout: text_system.layout_line(part, size, &whole, None),
                    decorations,
                })
            })
            .collect();
        Self {
            cursive: blank.map(|blank| {
                Arc::new(CursiveOverlay {
                    blanked: Arc::new(blanked(&self.layout, &ranges, blank)),
                    spans,
                })
            }),
            ..self
        }
    }

    /// The parts of `range` of `text` to shape and draw apart, each with the
    /// x of its left edge: the whole of it, or, in a row with right-to-left
    /// text, one per run of graphemes painted side by side one way.
    fn visual_parts(&self, text: &str, range: Range<usize>) -> Vec<(Range<usize>, f32)> {
        let Some(bidi) = &self.bidi else {
            let x = self.x_for_index(range.start);
            return vec![(range, x)];
        };
        let Some(part) = text.get(range.clone()) else {
            return Vec::new();
        };
        side_by_side(part.grapheme_indices(true).map(|(at, grapheme)| {
            let bytes = range.start + at..range.start + at + grapheme.len();
            let painted = bidi.visual_ranges(bytes.clone());
            let painted = painted.first().cloned().unwrap_or(0.0..0.0);
            (bytes, painted)
        }))
    }

    /// The colour of the byte at `index` of the shaped text.
    pub(crate) fn color_at(&self, index: usize) -> Option<Hsla> {
        let mut end = 0;
        self.decorations.iter().find_map(|run| {
            end += run.len as usize;
            (index < end).then_some(run.color)
        })
    }

    pub(crate) fn paint(
        &self,
        origin: Point<Pixels>,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = match &self.cursive {
            Some(cursive) => &cursive.blanked,
            None => &self.layout,
        };
        layout
            .paint(
                origin,
                line_height,
                TextAlign::Left,
                None,
                &self.decorations,
                window,
                cx,
            )
            .ok();
        let Some(cursive) = &self.cursive else {
            return;
        };
        // Where a layout's baseline is, below the middle of its row.
        let baseline = |layout: &LineLayout| (layout.ascent - layout.descent) / 2.;
        for span in &cursive.spans {
            let below = baseline(&self.layout) - baseline(&span.layout);
            let origin = point(origin.x + span.x, origin.y + below);
            (span.layout)
                .paint(
                    origin,
                    line_height,
                    TextAlign::Left,
                    None,
                    &span.decorations,
                    window,
                    cx,
                )
                .ok();
        }
    }

    /// The spans drawn in a cursive face over the row: the x each starts
    /// at, from the row's start, and its shaping.
    pub(crate) fn cursive_spans(&self) -> Vec<(Pixels, Arc<LineLayout>)> {
        (self.cursive.iter())
            .flat_map(|cursive| &cursive.spans)
            .map(|span| (span.x, span.layout.clone()))
            .collect()
    }
}

/// `runs` cut to the bytes of `range`.
fn runs_within<S: Copy>(runs: &[StyleRun<S>], range: &Range<usize>) -> Vec<StyleRun<S>> {
    let mut start = 0;
    let mut out = Vec::new();
    for run in runs {
        let end = start + run.len;
        let (from, to) = (start.max(range.start), end.min(range.end));
        if from < to {
            out.push(StyleRun {
                len: to - from,
                style: run.style,
            });
        }
        start = end;
    }
    out
}

/// `layout` with each glyph of the bytes in `ranges` turned into the `blank`
/// font's glyph, where and at the index it was: it draws nothing, whatever
/// the glyph was (an emoji takes no colour), and lines through struck text
/// are drawn as before, from where the glyphs are.
fn blanked(
    layout: &LineLayout,
    ranges: &[Range<usize>],
    (blank_font, blank): (FontId, GlyphId),
) -> LineLayout {
    let mut runs: Vec<ShapedRun> = Vec::with_capacity(layout.runs.len());
    for run in &layout.runs {
        // Its glyphs, a new run wherever they turn blank or back.
        let mut last = None;
        for glyph in &run.glyphs {
            let hide = ranges.iter().any(|range| range.contains(&glyph.index));
            let mut glyph = glyph.clone();
            if hide {
                glyph.id = blank;
                glyph.is_emoji = false;
            }
            if last != Some(hide) {
                last = Some(hide);
                runs.push(ShapedRun {
                    font_id: if hide { blank_font } else { run.font_id },
                    glyphs: Vec::new(),
                });
            }
            if let Some(run) = runs.last_mut() {
                run.glyphs.push(glyph);
            }
        }
    }
    LineLayout {
        font_size: layout.font_size,
        width: layout.width,
        ascent: layout.ascent,
        descent: layout.descent,
        runs,
        len: layout.len,
    }
}

/// Groups `graphemes`, in byte order with where each is painted, into the
/// runs painted side by side in one direction: each run's bytes and left x.
/// One with no width of its own joins the run it's in.
fn side_by_side(
    graphemes: impl IntoIterator<Item = (Range<usize>, Range<f32>)>,
) -> Vec<(Range<usize>, f32)> {
    let touch = |a: f32, b: f32| (a - b).abs() < 0.01;
    let mut out: Vec<(Range<usize>, f32)> = Vec::new();
    // Where the last run's last grapheme is painted, and whether the run
    // goes leftwards, once it has two.
    let mut last: Option<(Range<f32>, Option<bool>)> = None;
    for (bytes, painted) in graphemes {
        if painted.is_empty()
            && let Some((run, _)) = out.last_mut()
        {
            run.end = bytes.end;
            continue;
        }
        let joins = last.as_ref().and_then(|(before, leftwards)| {
            let left = touch(painted.end, before.start);
            let right = touch(painted.start, before.end);
            match leftwards {
                Some(true) => left.then_some(true),
                Some(false) => right.then_some(false),
                None => (left || right).then_some(left),
            }
        });
        match (joins, out.last_mut()) {
            (Some(_), Some((run, x))) => {
                run.end = bytes.end;
                *x = x.min(painted.start);
            }
            _ => out.push((bytes, painted.start)),
        }
        last = Some((painted, joins));
    }
    out
}

#[cfg(test)]
mod cursive_tests {
    use super::*;

    fn layout(glyphs: &[(usize, u32, bool)]) -> LineLayout {
        LineLayout {
            font_size: px(13.),
            width: px(48.),
            ascent: px(10.),
            descent: px(3.),
            runs: vec![ShapedRun {
                font_id: FontId(1),
                glyphs: (glyphs.iter())
                    .map(|&(index, id, is_emoji)| gpui::ShapedGlyph {
                        id: GlyphId(id),
                        position: point(px(index as f32 * 8.), px(0.)),
                        index,
                        is_emoji,
                    })
                    .collect(),
            }],
            len: 6,
        }
    }

    fn glyphs(layout: &LineLayout) -> Vec<(FontId, usize, GlyphId, bool)> {
        (layout.runs.iter())
            .flat_map(|run| {
                (run.glyphs.iter())
                    .map(|glyph| (run.font_id, glyph.index, glyph.id, glyph.is_emoji))
            })
            .collect()
    }

    #[test]
    fn blanking_goes_by_byte_index_whatever_the_order_and_the_glyph() {
        // Right to left, indices falling, the last an emoji.
        let row = layout(&[(4, 40, false), (2, 20, false), (0, 7, true)]);
        let blank = (FontId(9), GlyphId(3));
        let (text, emoji) = (FontId(1), FontId(9));
        let expected = |hidden: usize| -> Vec<_> {
            (glyphs(&row).into_iter())
                .map(|glyph| match glyph.1 == hidden {
                    true => (emoji, glyph.1, GlyphId(3), false),
                    false => (text, glyph.1, glyph.2, glyph.3),
                })
                .collect()
        };
        for (range, hidden) in [(4..6, 4), (0..2, 0)] {
            let blanked = blanked(&row, &[range], blank);
            assert_eq!(glyphs(&blanked), expected(hidden));
        }
    }

    #[test]
    fn a_span_is_split_where_it_is_painted_apart_or_turns() {
        // Left to right, side by side: one part.
        assert_eq!(
            side_by_side([(0..1, 0.0..8.), (1..2, 8.0..16.)]),
            [(0..2, 0.)]
        );
        // Wholly right to left: one part, from its leftmost edge.
        assert_eq!(
            side_by_side([(0..2, 16.0..24.), (2..4, 8.0..16.), (4..6, 0.0..8.)]),
            [(0..6, 0.)]
        );
        // Across a direction boundary: each visual region apart.
        assert_eq!(
            side_by_side([
                (0..1, 0.0..8.),
                (1..2, 8.0..16.),
                (2..4, 32.0..40.),
                (4..6, 24.0..32.),
            ]),
            [(0..2, 0.), (2..6, 24.)]
        );
        // A grapheme with no width stays in its run.
        assert_eq!(
            side_by_side([(0..1, 0.0..8.), (1..4, 8.0..8.), (4..5, 8.0..16.)]),
            [(0..5, 0.)]
        );
    }
}

impl Line {
    /// A line of this one's glyphs, as shaped: each moved along by what
    /// `moved` gives for its byte index, or left out if it gives nothing.
    pub(crate) fn with_glyphs_moved(
        &self,
        width: f32,
        moved: impl Fn(usize) -> Option<f32>,
    ) -> Self {
        let layout = &self.layout;
        let runs = (layout.runs.iter())
            .map(|run| ShapedRun {
                font_id: run.font_id,
                glyphs: (run.glyphs.iter())
                    .filter_map(|glyph| {
                        let by = moved(glyph.index)?;
                        let mut glyph = glyph.clone();
                        glyph.position.x += px(by);
                        Some(glyph)
                    })
                    .collect(),
            })
            .collect();
        let layout = Arc::new(LineLayout {
            font_size: layout.font_size,
            width: px(width),
            ascent: layout.ascent,
            descent: layout.descent,
            runs,
            len: layout.len,
        });
        // Its glyphs, cursive spans' too, are the layout's own: drawn italic.
        Self {
            bidi: (self.bidi.as_ref()).map(|bidi| Arc::new(bidi.placed(&layout))),
            layout,
            decorations: self.decorations.clone(),
            cursive: None,
        }
    }

    /// The byte index and x of each glyph, in the order they're painted.
    #[cfg(test)]
    pub(crate) fn glyphs(&self) -> Vec<(usize, Pixels)> {
        (self.layout.runs.iter())
            .flat_map(|run| &run.glyphs)
            .map(|glyph| (glyph.index, glyph.position.x))
            .collect()
    }

    /// The byte boundary of the shaped text closest to `x`.
    fn x_to_boundary(&self, x: f32) -> usize {
        MeasuredLine::index_for_x(self, x)
    }

    /// The byte index where the glyph under `x` starts, from the line's
    /// start; `None` at or past its width.
    fn char_index_at(&self, x: f32) -> Option<usize> {
        match &self.bidi {
            Some(bidi) => bidi.char_at(x),
            None => self.layout.index_for_x(px(x)),
        }
    }
}

impl MeasuredLine for Line {
    fn width(&self) -> f32 {
        self.layout.width.into()
    }

    fn x_for_index(&self, index: usize) -> f32 {
        match &self.bidi {
            Some(bidi) => bidi.x_for_index(index),
            None => self.layout.x_for_index(index).into(),
        }
    }

    fn index_for_x(&self, x: f32) -> usize {
        match &self.bidi {
            Some(bidi) => bidi.index_for_x(x),
            None => self.layout.closest_index_for_x(px(x)),
        }
    }

    /// One walk over the glyphs, finding each as
    /// [`LineLayout::x_for_index`] does: the first glyph at or after the
    /// index, or the line's end.
    fn xs_for_indexes(&self, indexes: &[usize], out: &mut Vec<f32>) {
        if self.bidi.is_some() {
            out.extend(indexes.iter().map(|&index| self.x_for_index(index)));
            return;
        }
        let mut glyphs = (self.layout.runs.iter())
            .flat_map(|run| run.glyphs.iter())
            .peekable();
        out.extend(indexes.iter().map(|&index| {
            while glyphs.next_if(|glyph| glyph.index < index).is_some() {}
            let x = glyphs
                .peek()
                .map_or(self.layout.width, |glyph| glyph.position.x);
            f32::from(x)
        }));
    }
    fn visual_ranges(&self, range: Range<usize>) -> Vec<Range<f32>> {
        match &self.bidi {
            Some(bidi) => bidi.visual_ranges(range),
            None => {
                let (start, end) = (self.x_for_index(range.start), self.x_for_index(range.end));
                vec![start.min(end)..start.max(end)]
            }
        }
    }
}

/// The decoration runs that colour a row: the style runs with adjacent
/// same-colour ones merged.
fn decoration_runs(runs: &[StyleRun<Hsla>]) -> Vec<DecorationRun> {
    colour_runs(runs)
}

/// [`decoration_runs`] of runs in any style: their colours, and a line
/// through the struck ones in their colour.
fn colour_runs<S: HighlightStyle>(runs: &[StyleRun<S>]) -> Vec<DecorationRun> {
    let mut out: Vec<DecorationRun> = Vec::with_capacity(runs.len());
    for run in runs {
        if run.len == 0 {
            continue;
        }
        let color = run.style.color();
        let strikethrough = (run.style.strikethrough()).then_some(StrikethroughStyle {
            thickness: px(STRIKETHROUGH_THICKNESS),
            color: Some(color),
        });
        match out.last_mut() {
            Some(last) if last.color == color && last.strikethrough == strikethrough => {
                last.len += run.len as u32
            }
            _ => out.push(DecorationRun {
                len: run.len as u32,
                color,
                background_color: None,
                underline: None,
                strikethrough,
            }),
        }
    }
    out
}

/// How thick the line through struck text is, as deprecated diagnostics'.
const STRIKETHROUGH_THICKNESS: f32 = 1.;

/// How a span of the text area's text is drawn: its colour, whether its
/// face is italic, cursive or bold, and whether a line is drawn through it,
/// as the theme's `[syntax_style]` gives a capture. The line is a
/// decoration, not a face: struck text is shaped as it would be without it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanStyle {
    pub color: Hsla,
    pub italic: bool,
    /// In the cursive font ([`Faces::with_cursive`]), else as `italic`.
    pub cursive: bool,
    pub bold: bool,
    pub strikethrough: bool,
}

impl SpanStyle {
    /// `color` in the plain face.
    pub fn plain(color: Hsla) -> Self {
        Self {
            color,
            italic: false,
            cursive: false,
            bold: false,
            strikethrough: false,
        }
    }

    /// `color` in the face `style` gives: `None` is the plain face.
    pub fn new(color: Hsla, style: Option<fe_config::FontStyle>) -> Self {
        let style = style.unwrap_or_default();
        Self {
            color,
            italic: style.italic,
            cursive: style.cursive,
            bold: style.bold,
            strikethrough: style.strikethrough,
        }
    }

    /// Whether it's drawn in another face than the plain one.
    pub fn changes_face(&self) -> bool {
        self.italic || self.cursive || self.bold
    }
}

impl From<Hsla> for SpanStyle {
    fn from(color: Hsla) -> Self {
        Self::plain(color)
    }
}

/// What the highlights of a row are drawn in: [`SpanStyle`] for the text
/// area, a colour alone for what draws no faces (the minimap).
pub(crate) trait HighlightStyle: Copy + PartialEq {
    fn plain(color: Hsla) -> Self;
    /// In `color` and `style`; `None` when that's how the text is drawn
    /// anyway: no colour of its own, and a face it doesn't draw or the
    /// plain one.
    fn styled(color: Option<Hsla>, style: Option<fe_config::FontStyle>, text: Hsla)
    -> Option<Self>;
    fn color(self) -> Hsla;
    fn with_color(self, color: Hsla) -> Self;
    /// Whether it draws faces, so [`Self::bold`] can change anything.
    const FACES: bool;
    /// The same colour in the bold face.
    fn bold(self) -> Self;
    /// The same, struck through where it draws strikes.
    fn struck(self) -> Self;
    /// The same with `face` added to its own, where it draws faces.
    fn with_face(self, face: fe_config::FontStyle) -> Self;
    /// Whether a line is drawn through it.
    fn strikethrough(self) -> bool;
}

impl HighlightStyle for Hsla {
    fn plain(color: Hsla) -> Self {
        color
    }

    fn styled(color: Option<Hsla>, _: Option<fe_config::FontStyle>, _: Hsla) -> Option<Self> {
        color
    }

    fn color(self) -> Hsla {
        self
    }

    fn with_color(self, color: Hsla) -> Self {
        color
    }

    const FACES: bool = false;

    fn bold(self) -> Self {
        self
    }

    fn struck(self) -> Self {
        self
    }

    fn with_face(self, _: fe_config::FontStyle) -> Self {
        self
    }

    fn strikethrough(self) -> bool {
        false
    }
}

impl HighlightStyle for SpanStyle {
    fn plain(color: Hsla) -> Self {
        SpanStyle::plain(color)
    }

    fn styled(
        color: Option<Hsla>,
        style: Option<fe_config::FontStyle>,
        text: Hsla,
    ) -> Option<Self> {
        let style = SpanStyle::new(color.unwrap_or(text), style);
        (color.is_some() || style.changes_face() || style.strikethrough).then_some(style)
    }

    fn color(self) -> Hsla {
        self.color
    }

    fn with_color(self, color: Hsla) -> Self {
        Self { color, ..self }
    }

    const FACES: bool = true;

    fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    fn struck(self) -> Self {
        Self {
            strikethrough: true,
            ..self
        }
    }

    fn with_face(self, face: fe_config::FontStyle) -> Self {
        Self {
            italic: self.italic || face.italic,
            cursive: self.cursive || face.cursive,
            bold: self.bold || face.bold,
            strikethrough: self.strikethrough || face.strikethrough,
            ..self
        }
    }

    fn strikethrough(self) -> bool {
        self.strikethrough
    }
}

/// The weight bold spans are drawn at, Bold, which the bundled code family
/// has. A family with a SemiBold and no Bold matches it with that, its
/// heaviest face, by the usual font matching.
const BOLD_WEIGHT: FontWeight = FontWeight::BOLD;

/// The faces of a code font that spans are drawn in: the font itself, and
/// its italic, bold and bold italic. A face drawn at another advance than
/// the font's own (a family whose italic is wider, say) would put a row's
/// columns out of line with the rest, so the font's own face draws it
/// instead. Cursive spans are drawn in the italic, or over the row in a
/// cursive family scaled to the font's advance ([`Faces::with_cursive`]).
#[derive(Clone, Debug)]
pub struct Faces {
    /// By [`Faces::index`].
    fonts: [Font; 4],
    /// Where [`Faces::with_cursive`] fitted a cursive family.
    cursive: Option<CursiveFaces>,
}

/// A cursive family's faces, fitted to a code font's advance.
#[derive(Clone, Debug)]
struct CursiveFaces {
    /// The cursive face and its bold, by `bold`: the cursive face again
    /// where the bold's advance isn't the same.
    fonts: [Font; 2],
    /// The italic and bold italic slots' fonts that a cursive run is shaped
    /// in, in the row's layout, by `bold`, each marked by a feature no font
    /// has ([`CURSIVE_MARK`]) as a font of its own: its run then stays a
    /// run of its own beside an italic one, or a plain one where the italic
    /// fell back to the plain face, and [`Faces::keep_ligatures`] sees its
    /// edges.
    marked: [Font; 2],
    /// The size the cursive faces are drawn at, where their `m` is as wide
    /// as the code font's.
    size: Pixels,
}

/// The OpenType feature tag that marks the fonts cursive runs are shaped
/// in, in a row's layout: an uppercase tag, which is for private use, so no
/// font has the feature and setting it changes no glyph.
const CURSIVE_MARK: &str = "CRSV";

impl CursiveFaces {
    /// `cursive`'s faces drawn at the size where its `m` is as wide as the
    /// plain face of `fonts` at `font_size`, `None` if either can't be
    /// measured.
    fn fit(
        text_system: &TextSystem,
        fonts: &[Font; 4],
        cursive: &Font,
        font_size: Pixels,
    ) -> Option<Self> {
        let advance = |font: &Font, size: Pixels| {
            let id = text_system.resolve_font(font);
            let width = f32::from(text_system.advance(id, size, 'm').ok()?.width);
            (width > 0. && width.is_finite()).then_some(width)
        };
        let own = advance(&fonts[0], font_size)?;
        let size = px(f32::from(font_size) * own / advance(cursive, font_size)?);
        let fitted = advance(cursive, size)?;
        let bold = Font {
            weight: BOLD_WEIGHT,
            ..cursive.clone()
        };
        let bold = match advance(&bold, size) == Some(fitted) {
            true => bold,
            false => cursive.clone(),
        };
        let mark = |font: &Font, bold: bool| {
            let mut features = font.features.tag_value_list().to_vec();
            features.push((CURSIVE_MARK.into(), u32::from(bold)));
            Font {
                features: gpui::FontFeatures(Arc::new(features)),
                ..font.clone()
            }
        };
        Some(Self {
            fonts: [cursive.clone(), bold],
            marked: [mark(&fonts[1], false), mark(&fonts[3], true)],
            size,
        })
    }
}

impl Faces {
    /// `font`'s faces as `text_system` resolves them at `font_size`.
    pub fn new(text_system: &TextSystem, font: &Font, font_size: Pixels) -> Self {
        let advance = |font: &Font| {
            let id = text_system.resolve_font(font);
            (text_system.advance(id, font_size, 'm').ok()).map(|advance| advance.width)
        };
        let own = advance(font);
        let face = |italic: bool, bold: bool| {
            let face = Font {
                weight: if bold { BOLD_WEIGHT } else { font.weight },
                style: if italic {
                    gpui::FontStyle::Italic
                } else {
                    font.style
                },
                ..font.clone()
            };
            match advance(&face) == own {
                true => face,
                false => font.clone(),
            }
        };
        Self {
            fonts: [
                font.clone(),
                face(true, false),
                face(false, true),
                face(true, true),
            ],
            cursive: None,
        }
    }

    /// These faces with `cursive`'s, as `text_system` resolves them, for
    /// cursive spans: its face and its bold (`BOLD_WEIGHT`, where its
    /// advance is the same as the face's), drawn at the size where its `m`
    /// is as wide as the plain face's at `font_size`. Where either advance
    /// can't be measured, cursive spans are drawn italic, as they are
    /// without this.
    pub fn with_cursive(self, text_system: &TextSystem, cursive: &Font, font_size: Pixels) -> Self {
        Self {
            cursive: CursiveFaces::fit(text_system, &self.fonts, cursive, font_size),
            ..self
        }
    }

    /// The font `style` is drawn in, in a row's layout: a cursive span's
    /// is the italic's, which the cursive face is drawn over.
    pub fn font(&self, style: &SpanStyle) -> &Font {
        &self.fonts[Self::index(style)]
    }

    /// The cursive face `style` is drawn in over a row, and the size it's
    /// drawn at, where it's cursive and a cursive family was fitted.
    pub fn cursive_font(&self, style: &SpanStyle) -> Option<(&Font, Pixels)> {
        let cursive = self.cursive.as_ref().filter(|_| style.cursive)?;
        Some((&cursive.fonts[usize::from(style.bold)], cursive.size))
    }

    /// The slot of `style`'s face: cursive is italic.
    fn index(style: &SpanStyle) -> usize {
        usize::from(style.italic || style.cursive) | (usize::from(style.bold) << 1)
    }

    /// Which face `style` is shaped in, in a row's layout: [`Self::index`],
    /// or past the four slots where it's cursive and a cursive family was
    /// fitted, so that a cursive run is a run of its own ([`Self::shaped`]).
    fn face(&self, style: &SpanStyle) -> usize {
        match style.cursive && self.cursive.is_some() {
            true => 4 + usize::from(style.bold),
            false => Self::index(style),
        }
    }

    /// The font a [`Self::face`] is shaped in, in a row's layout.
    fn shaped(&self, face: usize) -> &Font {
        match (face.checked_sub(4), &self.cursive) {
            (Some(bold), Some(cursive)) => &cursive.marked[bold.min(1)],
            _ => &self.fonts[face & 3],
        }
    }

    /// The bytes of a row that `runs` (as [`text_runs`] made them, after
    /// [`Self::keep_ligatures`]) shape in a cursive face, which is drawn
    /// over them: each with that face and the size it's drawn at.
    pub fn cursive_runs(&self, runs: &[TextRun]) -> Vec<(Range<usize>, Font, Pixels)> {
        let Some(cursive) = &self.cursive else {
            return Vec::new();
        };
        let mut out: Vec<(Range<usize>, Font, Pixels)> = Vec::new();
        let mut start = 0;
        for run in runs {
            let end = start + run.len;
            let face = (cursive.marked.iter()).position(|marked| *marked == run.font);
            if let Some(bold) = face
                && end > start
            {
                out.push((start..end, cursive.fonts[bold].clone(), cursive.size));
            }
            start = end;
        }
        out
    }
    /// `runs` over `text` with each face change that falls inside a
    /// ligature of `plain`, the text shaped in the plain face alone, moved to
    /// the ligature's end, so it's drawn whole in the face of the run it
    /// starts in, as a colour change inside it leaves it whole: a shaper
    /// cuts a ligature where the font changes. A ligature is one glyph for
    /// several characters, or (as in Fira Code's) characters each drawn in
    /// another glyph than `isolated` gives it alone in the plain face.
    pub fn keep_ligatures(
        text: &str,
        plain: &LineLayout,
        isolated: impl Fn(char) -> Option<GlyphId>,
        runs: &mut Vec<TextRun>,
    ) {
        let mut glyphs: Vec<(usize, GlyphId)> = (plain.runs.iter())
            .flat_map(|run| run.glyphs.iter().map(|glyph| (glyph.index, glyph.id)))
            .collect();
        glyphs.sort_unstable_by_key(|&(index, _)| index);
        let len: usize = runs.iter().map(|run| run.len).sum();
        let char_at = |at: usize| text.get(at..).and_then(|rest| rest.chars().next());
        // Whether the character at `at` is drawn in a glyph of its own that
        // its neighbours chose.
        let substituted = |at: usize| {
            let Ok(ix) = glyphs.binary_search_by_key(&at, |&(index, _)| index) else {
                return false;
            };
            char_at(at)
                .and_then(&isolated)
                .is_some_and(|own| own != glyphs[ix].1)
        };
        let before = |at: usize| text[..at].char_indices().next_back().map(|(ix, _)| ix);
        let mut kept: Vec<TextRun> = Vec::with_capacity(runs.len());
        let (mut start, mut end) = (0, 0);
        for run in runs.drain(..) {
            end += run.len;
            let next = glyphs.partition_point(|&(index, _)| index < end);
            let cut = if end >= len || !text.is_char_boundary(end) {
                end
            } else if next > 0 && glyphs.get(next).map(|&(index, _)| index) != Some(end) {
                // Inside one glyph: to its end.
                glyphs.get(next).map_or(len, |&(index, _)| index)
            } else if before(end).is_some_and(substituted) && substituted(end) {
                // Inside a run of substituted glyphs: to its end.
                let mut at = end;
                while at < len && substituted(at) {
                    at += char_at(at).map_or(1, char::len_utf8);
                }
                at
            } else {
                end
            };
            let cut = cut.max(start).min(len);
            if cut > start {
                match kept.last_mut() {
                    Some(last) if last.font == run.font => last.len += cut - start,
                    _ => kept.push(TextRun {
                        len: cut - start,
                        ..run
                    }),
                }
                start = cut;
            }
        }
        if let Some(last) = kept.last_mut() {
            last.len += len - start;
        }
        *runs = kept;
    }
}

/// The text runs `text` is shaped in, over `runs`, into `out`: one in the
/// plain face while no run changes it, else one per change of face, colours
/// left to the decoration runs, so a row is cut no more than its faces cut
/// it. A run of spaces alone, which draws nothing and is as wide in every
/// face, takes the face before it (the first, the face after it): an
/// indented comment is one run, as each run costs the shaper about as much
/// as a row. A space a combining mark follows is no such run: its cluster
/// draws the mark. A face changes only between grapheme clusters: a cluster
/// a run starts inside is drawn in the face of the run it starts in.
pub fn text_runs(text: &str, runs: &[StyleRun<SpanStyle>], faces: &Faces, out: &mut Vec<TextRun>) {
    let run = |len: usize, font: &Font| TextRun {
        len,
        font: font.clone(),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    out.clear();
    if !runs
        .iter()
        .any(|run| run.len > 0 && run.style.changes_face())
    {
        out.push(run(text.len(), &faces.fonts[0]));
        return;
    }
    // Each face's end, adjacent runs of one face as one.
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut end = 0;
    for run in runs.iter().filter(|run| run.len > 0) {
        let start = end;
        end += run.len;
        // Whole clusters of spaces alone: a space a mark follows is a cluster
        // with it, drawn in the face its run gives it.
        let spaces = (text.get(start..end)).is_some_and(|run| run.bytes().all(|byte| byte == b' '))
            && cluster_end(text, end) == end;
        let face = faces.face(&run.style);
        match ends.last_mut() {
            Some((last, at)) if *last == face || spaces => *at = end,
            // Leading spaces: the next face starts at the row's start.
            None if spaces => {}
            _ => ends.push((face, end)),
        }
    }
    if ends.is_empty() {
        out.push(run(text.len(), &faces.fonts[0]));
        return;
    }
    let count = ends.len();
    let mut start = 0;
    let mut last_face = None;
    for (ix, (face, end)) in ends.into_iter().enumerate() {
        // The last ends with the text whatever the runs add up to.
        let end = match ix + 1 == count {
            true => text.len(),
            false => cluster_end(text, end),
        };
        if end <= start {
            continue;
        }
        match out.last_mut() {
            Some(last) if last_face == Some(face) => last.len += end - start,
            _ => out.push(run(end - start, faces.shaped(face))),
        }
        last_face = Some(face);
        start = end;
    }
}

/// `at`, or the end of the grapheme cluster it's inside of `text`.
fn cluster_end(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    let mut at = at;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    let mut cursor = unicode_segmentation::GraphemeCursor::new(at, text.len(), true);
    match cursor.is_boundary(text, 0) {
        Ok(false) => (cursor.next_boundary(text, 0).ok().flatten()).unwrap_or(text.len()),
        _ => at,
    }
}

/// Shapes text in its spans' faces ([`text_runs`]), resolving the faces
/// once a row first draws one, so rows in the plain face alone cost what
/// they did before there were faces, and the cursive faces once a row first
/// draws a cursive span.
#[derive(Default)]
pub(crate) struct FaceShaping {
    faces: Option<Faces>,
    /// The font cursive spans are drawn in ([`Faces::with_cursive`]), and
    /// whether `faces` has been fitted to it.
    cursive: Option<Font>,
    cursive_fitted: bool,
    /// The text runs of the last row laid out in its spans' faces; empty
    /// after one laid out in the plain face alone.
    runs: Vec<TextRun>,
}

impl FaceShaping {
    /// Draws cursive spans in `cursive`, where it's set, else italic.
    pub(crate) fn with_cursive(cursive: Option<Font>) -> Self {
        Self {
            cursive,
            ..Self::default()
        }
    }

    /// The bytes of the last row laid out that are drawn in a cursive face
    /// over its layout, with that face and its size
    /// ([`Faces::cursive_runs`]).
    pub(crate) fn cursive_runs(&self) -> Vec<(Range<usize>, Font, Pixels)> {
        match &self.faces {
            Some(faces) => faces.cursive_runs(&self.runs),
            None => Vec::new(),
        }
    }

    /// `text` over `runs`, shaped by `text_system` in the faces of `font`.
    pub(crate) fn layout(
        &mut self,
        text_system: &WindowTextSystem,
        font: &Font,
        font_size: Pixels,
        text: &str,
        runs: &[StyleRun<SpanStyle>],
    ) -> Arc<LineLayout> {
        let faces = match runs
            .iter()
            .any(|run| run.len > 0 && run.style.changes_face())
        {
            true => (self.faces).get_or_insert_with(|| Faces::new(text_system, font, font_size)),
            false => {
                self.runs.clear();
                let whole = [whole_run(font, text.len())];
                return text_system.layout_line(text, font_size, &whole, None);
            }
        };
        if !self.cursive_fitted && runs.iter().any(|run| run.len > 0 && run.style.cursive) {
            self.cursive_fitted = true;
            if let Some(cursive) = &self.cursive {
                faces.cursive = CursiveFaces::fit(text_system, &faces.fonts, cursive, font_size);
            }
        }
        text_runs(text, runs, faces, &mut self.runs);
        if ligature_risk(text, &self.runs) {
            let whole = [whole_run(font, text.len())];
            let plain = text_system.layout_line(text, font_size, &whole, None);
            // A character's own glyph: it shaped alone, which the text
            // system caches.
            let isolated = |ch: char| {
                let mut buf = [0; 4];
                let one = ch.encode_utf8(&mut buf);
                let run = [TextRun {
                    len: one.len(),
                    ..whole[0].clone()
                }];
                let line = text_system.layout_line(one, font_size, &run, None);
                (line.runs.first()?.glyphs.first()).map(|glyph| glyph.id)
            };
            Faces::keep_ligatures(text, &plain, isolated, &mut self.runs);
        }
        text_system.layout_line(text, font_size, &self.runs, None)
    }
}

/// Whether a face changes between two ASCII punctuation characters of
/// `text`, where code fonts' ligatures (`->`, `!=`, `**`) form.
fn ligature_risk(text: &str, runs: &[TextRun]) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    runs.split_last().is_some_and(|(_, inner)| {
        inner.iter().any(|run| {
            at += run.len;
            at > 0
                && (bytes.get(at - 1)).is_some_and(u8::is_ascii_punctuation)
                && (bytes.get(at)).is_some_and(u8::is_ascii_punctuation)
        })
    })
}

/// Shapes the text area's rows in their spans' faces ([`FaceShaping`]),
/// with [`Shaper`]'s font as the plain one.
pub(crate) struct StyledShaper {
    shaper: Shaper,
    faces: FaceShaping,
    /// The plain face's digits, probed once a number is first shaped:
    /// `Some(None)` where they can't be placed without shaping.
    digits: Option<Option<Digits>>,
}

impl StyledShaper {
    pub(crate) fn new(shaper: Shaper) -> Self {
        Self {
            shaper,
            faces: FaceShaping::default(),
            digits: None,
        }
    }

    /// Draws cursive spans in `cursive`, where it's set
    /// ([`EditorTheme::cursive_font`]), else italic.
    pub(crate) fn with_cursive(self, cursive: Option<Font>) -> Self {
        Self {
            faces: FaceShaping::with_cursive(cursive),
            ..self
        }
    }

    /// The shaper of colour runs alone, in the plain face.
    pub(crate) fn plain(&mut self) -> &mut Shaper {
        &mut self.shaper
    }
}

impl TextMeasure for StyledShaper {
    type Style = SpanStyle;
    type Line = Line;

    fn shape(&mut self, text: &str, runs: &[StyleRun<SpanStyle>]) -> Line {
        let Shaper {
            text_system,
            font,
            font_size,
        } = &self.shaper;
        let layout = (self.faces).layout(text_system, font, *font_size, text, runs);
        let line = self.shaper.line(text, layout, colour_runs(runs));
        let cursive = self.faces.cursive_runs();
        match cursive.is_empty() {
            true => line,
            false => line.with_cursive(text, runs, cursive, text_system),
        }
    }

    /// Placed from the plain face's digits where they're tabular
    /// ([`Digits`]), else shaped.
    fn shape_digits(&mut self, digits: &str, style: &SpanStyle) -> Line {
        let run = [StyleRun {
            len: digits.len(),
            style: *style,
        }];
        let placeable = !style.changes_face() && digits.bytes().all(|b| b.is_ascii_digit());
        let Shaper {
            text_system,
            font,
            font_size,
        } = &self.shaper;
        let probed = placeable.then(|| {
            self.digits.get_or_insert_with(|| {
                let pairs = DIGIT_PAIRS.as_str();
                let whole = [whole_run(font, pairs.len())];
                Digits::probe(
                    pairs,
                    &text_system.layout_line(pairs, *font_size, &whole, None),
                )
            })
        });
        match probed.and_then(|probed| probed.as_ref()?.layout(digits)) {
            Some(layout) => self
                .shaper
                .line(digits, Arc::new(layout), colour_runs(&run)),
            None => self.shape(digits, &run),
        }
    }
}

/// Every ordered pair of digits, side by side: `000102…9899`.
static DIGIT_PAIRS: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| (0..100).map(|n| format!("{n:02}")).collect());

/// A face's digits, where each is one glyph, the same whatever digit is
/// beside it, a fixed pitch apart: tabular figures with no kerning or
/// contextual forms between them, as code fonts' are. A number is then
/// placed from them as its shaping would place it, rather than shaped,
/// which each row a jump scrolls to would otherwise have its line number
/// be (T975).
#[derive(Clone, Debug)]
pub(crate) struct Digits {
    font_id: FontId,
    /// Each digit's glyph and whether it's an emoji's.
    glyphs: [(GlyphId, bool); 10],
    /// The x of each glyph of the probe, then its width: where the shaper
    /// put the `n`th digit of any number, and ended one of `n` digits.
    xs: Vec<Pixels>,
    font_size: Pixels,
    ascent: Pixels,
    descent: Pixels,
}

impl Digits {
    /// The digits of `layout`, the shaping of `probe` (ASCII digits alone),
    /// if every glyph is its digit's own, at the same place a fixed pitch
    /// would put it. Shaped with each pair of digits side by side, so kerning
    /// or a contextual form between any two shows.
    pub(crate) fn probe(probe: &str, layout: &LineLayout) -> Option<Self> {
        let [run] = layout.runs.as_slice() else {
            return None;
        };
        if run.glyphs.len() != probe.len() || probe.is_empty() {
            return None;
        }
        let pitch = f32::from(layout.width) / probe.len() as f32;
        let mut glyphs: [Option<(GlyphId, bool)>; 10] = [None; 10];
        for ((ix, digit), glyph) in probe.bytes().enumerate().zip(&run.glyphs) {
            let digit = usize::from(digit.checked_sub(b'0').filter(|digit| *digit < 10)?);
            let placed = glyph.index == ix
                && f32::from(glyph.position.y) == 0.
                && (f32::from(glyph.position.x) - pitch * ix as f32).abs() <= DIGIT_SLACK;
            let own = *glyphs[digit].get_or_insert((glyph.id, glyph.is_emoji));
            if !placed || own != (glyph.id, glyph.is_emoji) {
                return None;
            }
        }
        if glyphs.iter().any(Option::is_none) {
            return None;
        }
        let xs = (run.glyphs.iter().map(|glyph| glyph.position.x))
            .chain([layout.width])
            .collect();
        Some(Self {
            font_id: run.font_id,
            glyphs: glyphs.map(|glyph| glyph.unwrap_or((GlyphId(0), false))),
            xs,
            font_size: layout.font_size,
            ascent: layout.ascent,
            descent: layout.descent,
        })
    }

    /// `digits` (ASCII digits alone) laid out as shaping would, unless
    /// there are more than the probe had.
    pub(crate) fn layout(&self, digits: &str) -> Option<LineLayout> {
        let width = *self.xs.get(digits.len())?;
        let glyphs = (digits.bytes().enumerate())
            .map(|(ix, digit)| {
                let (id, is_emoji) = self.glyphs[usize::from(digit - b'0')];
                gpui::ShapedGlyph {
                    id,
                    position: point(self.xs[ix], px(0.)),
                    index: ix,
                    is_emoji,
                }
            })
            .collect();
        Some(LineLayout {
            font_size: self.font_size,
            width,
            ascent: self.ascent,
            descent: self.descent,
            runs: vec![ShapedRun {
                font_id: self.font_id,
                glyphs,
            }],
            len: digits.len(),
        })
    }
}

/// How far, in pixels, a probed digit may be from where its pitch puts it:
/// CoreText sums advances in floating point.
const DIGIT_SLACK: f32 = 0.01;

/// One run in `font` over `len` bytes, the colours left to decoration runs.
fn whole_run(font: &Font, len: usize) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Measures text with the window's shaper, in the editor font.
#[derive(Clone)]
pub(crate) struct Shaper {
    text_system: Arc<WindowTextSystem>,
    font: Font,
    font_size: Pixels,
}

impl Shaper {
    /// Shapes in the editor font, for what's laid out at paint time.
    pub(crate) fn editor_font(theme: &EditorTheme, window: &Window) -> Self {
        Self {
            text_system: window.text_system().clone(),
            font: theme.font(),
            font_size: theme.font_size,
        }
    }

    /// Shapes in the design's UI small: the UI's sans family
    /// ([`crate::ui_font_family`]) at medium weight, two pixels under the
    /// editor's size (11 at its default 13), as the hover card's footer.
    /// Inlay hints and lens rows are set in it.
    pub(crate) fn ui_small(
        theme: &EditorTheme,
        text_system: Arc<WindowTextSystem>,
        cx: &App,
    ) -> Self {
        Self {
            text_system,
            font: Font {
                weight: FontWeight::MEDIUM,
                ..gpui::font(crate::ui_font_family(cx))
            },
            font_size: (theme.font_size - px(UI_SMALL_LESS)).max(px(1.)),
        }
    }

    /// The font it shapes in.
    pub(crate) fn font(&self) -> &Font {
        &self.font
    }

    /// The size it shapes at.
    pub(crate) fn font_size(&self) -> Pixels {
        self.font_size
    }
}

/// How much smaller than the editor's text the design's UI small is.
const UI_SMALL_LESS: f32 = 2.;

impl TextMeasure for Shaper {
    type Style = Hsla;
    type Line = Line;

    fn shape(&mut self, text: &str, runs: &[StyleRun<Hsla>]) -> Line {
        let whole = [whole_run(&self.font, text.len())];
        let layout = (self.text_system).layout_line(text, self.font_size, &whole, None);
        self.line(text, layout, decoration_runs(runs))
    }
}

impl Shaper {
    /// `text`, shaped as `layout`, coloured by `decorations`.
    fn line(&self, text: &str, layout: Arc<LineLayout>, decorations: Vec<DecorationRun>) -> Line {
        Line::with_advances(text, layout, decorations, |font_id, ch| {
            char_advance(&self.text_system, font_id, self.font_size, ch)
        })
    }
}

/// A char's advance in pixels in a font.
pub(crate) fn char_advance(
    text_system: &WindowTextSystem,
    font_id: FontId,
    font_size: Pixels,
    ch: char,
) -> Option<f32> {
    let advance = text_system.advance(font_id, font_size, ch).ok()?;
    Some(advance.width.into())
}

/// Clusters [`GlyphWidths`] holds before it drops them all.
const MAX_CACHED_CLUSTERS: usize = 4096;

/// Char and grapheme cluster widths in the editor font, in pixels, for soft
/// wrap and long rows. Shapes each char and multi-char cluster once, so
/// fallback fonts are measured too, and so are clusters drawn as one glyph,
/// such as emoji sequences. Clusters are cached by a hash of their text, so
/// a long one isn't kept.
#[derive(Clone)]
pub(crate) struct GlyphWidths {
    text_system: Arc<TextSystem>,
    font: Font,
    font_id: FontId,
    font_size: Pixels,
    cache: HashMap<char, f32>,
    clusters: HashMap<u64, f32>,
}

impl GlyphWidths {
    pub(crate) fn new(text_system: Arc<TextSystem>, font: &Font, font_size: Pixels) -> Self {
        Self {
            font_id: text_system.resolve_font(font),
            text_system,
            font: font.clone(),
            font_size,
            cache: HashMap::new(),
            clusters: HashMap::new(),
        }
    }
}

impl CharWidth for GlyphWidths {
    fn char_width(&mut self, ch: char) -> f32 {
        let Self {
            text_system,
            font_id,
            font_size,
            cache,
            ..
        } = self;
        *cache
            .entry(ch)
            .or_insert_with(|| text_system.layout_width(*font_id, *font_size, ch).into())
    }

    /// Shapes `cluster` whole, unless it's longer than
    /// [`MAX_CLUSTER_BYTES`], such as thousands of stacked combining marks:
    /// then it sums its chars' widths rather than shape it, as the row index
    /// does for such clusters, so the work stays bounded.
    fn cluster_width(&mut self, cluster: &str) -> f32 {
        let mut chars = cluster.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return self.char_width(ch);
        }
        if cluster.len() > MAX_CLUSTER_BYTES {
            return cluster.chars().map(|ch| self.char_width(ch)).sum();
        }
        let key = {
            let mut hasher = DefaultHasher::new();
            cluster.hash(&mut hasher);
            hasher.finish()
        };
        if let Some(&width) = self.clusters.get(&key) {
            return width;
        }
        if self.clusters.len() >= MAX_CACHED_CLUSTERS {
            self.clusters.clear();
        }
        // A text system of its own, whose line cache goes with it, rather
        // than a window's, which would keep each cluster until its frame
        // ends.
        let shaper = WindowTextSystem::new(self.text_system.clone());
        let run = TextRun {
            len: cluster.len(),
            font: self.font.clone(),
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let width = shaper
            .layout_line(cluster, self.font_size, &[run], None)
            .width
            .into();
        self.clusters.insert(key, width);
        width
    }
}

#[cfg(test)]
mod line_position_tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn xs_at_once_are_xs_one_at_a_time(cx: &mut TestAppContext) {
        let mut shaper = Shaper {
            text_system: Arc::new(WindowTextSystem::new(cx.text_system().clone())),
            font: gpui::font("Menlo"),
            font_size: px(13.),
        };
        for text in ["", "let x = 1;", "a\u{301}b 😀 →\tz", "fi ffi ->"] {
            let line = shaper.shape(text, &[]);
            let indexes: Vec<usize> = (0..=text.len())
                .filter(|&index| text.is_char_boundary(index))
                .collect();
            let mut xs = Vec::new();
            line.xs_for_indexes(&indexes, &mut xs);
            let one_by_one: Vec<f32> = indexes.iter().map(|&ix| line.x_for_index(ix)).collect();
            assert_eq!(xs, one_by_one, "{text:?}");
        }
    }
}

#[cfg(test)]
mod glyph_width_tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn clusters_are_shaped_whole_up_to_the_limit(cx: &mut TestAppContext) {
        let text_system = cx.text_system().clone();
        let font = gpui::font("Menlo");
        let mut widths = GlyphWidths::new(text_system.clone(), &font, px(13.));
        let shaper = WindowTextSystem::new(text_system);
        // A combining enclosing circle is 3 bytes.
        let longest = format!("a{}", "\u{20dd}".repeat((MAX_CLUSTER_BYTES - 1) / 3));
        assert_eq!(longest.len(), MAX_CLUSTER_BYTES);
        for cluster in ["e\u{301}".to_string(), longest] {
            let run = TextRun {
                len: cluster.len(),
                font: font.clone(),
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let whole: f32 = shaper
                .layout_line(&cluster, px(13.), &[run], None)
                .width
                .into();
            assert_eq!(widths.cluster_width(&cluster), whole);
        }
        // Cached by hash: neither cluster's text is kept.
        assert_eq!(widths.clusters.len(), 2);
        assert_eq!(widths.cluster_width("x"), widths.char_width('x'));
        assert_eq!(widths.clusters.len(), 2);

        // A longer one is measured char by char, not shaped or cached.
        let long = format!("a{}", "\u{20dd}".repeat(1 << 16));
        let summed = long.chars().map(|ch| widths.char_width(ch)).sum::<f32>();
        assert_eq!(widths.cluster_width(&long), summed);
        assert_eq!(widths.clusters.len(), 2);
    }
}

/// The text area's accessible text, shared by the editor element, which
/// builds it in prepaint, and the text area's node, which pushes it.
pub(crate) type A11yTextCell = std::rc::Rc<std::cell::RefCell<A11yTextState>>;

#[derive(Default)]
pub(crate) struct A11yTextState {
    /// This frame's, while a screen reader is on.
    pub(crate) text: Option<a11y_text::A11yText>,
    /// The runs' node ids in the tree last sent, for a screen reader's
    /// selection.
    ids: HashMap<gpui::accesskit::NodeId, a11y_text::RunKey>,
}

/// The [`a11y_text::A11yText`] of `layout`'s frame, with the primary
/// selection, read-only if the editor is or outside vim's typing modes.
fn build_a11y_text(layout: &mut FrameLayout, view: &EditorView, scale: f32) -> a11y_text::A11yText {
    let model = &view.model;
    let primary = model.primary_selection();
    a11y_text::build(a11y_text::Input {
        display: model.display(),
        frame: &layout.frame,
        long_rows: &mut layout.long_rows,
        widths: &mut layout.glyph_widths,
        tab_size: layout.tab_size,
        anchor: primary.tail(),
        head: primary.head(),
        origin: (layout.origin.x.into(), layout.origin.y.into()),
        scale,
        cap: a11y_text::Cap::EDITOR,
        read_only: view.is_read_only() || !view.accepts_text(),
    })
}

/// `area`, the text area's node, with the text runs in `cell` as its
/// children, the selection and read-only state on it, and a handler for a
/// screen reader's `SetTextSelection`. It's the focused node while the
/// editor is focused.
pub(crate) fn attach_a11y_text<E: gpui::StatefulInteractiveElement>(
    area: E,
    cell: A11yTextCell,
    focused: bool,
    cx: &mut Context<EditorView>,
) -> E {
    use gpui::accesskit::{Action, ActionData};
    let built = cell.clone();
    let area = area.a11y_synthetic_children(move |builder| {
        let mut state = built.borrow_mut();
        let A11yTextState { text, ids } = &mut *state;
        ids.clear();
        let Some(text) = text else {
            return;
        };
        let keys: HashMap<_, _> = (text.runs.iter())
            .map(|run| {
                let key = run.key;
                (
                    key,
                    builder.synthetic_node_id((key.buffer_row, key.segment)),
                )
            })
            .collect();
        let nodes = text.write(builder.parent_node(), |key| keys[&key]);
        for ((id, node), run) in nodes.into_iter().zip(&text.runs) {
            if builder.push_child(id, node) {
                ids.insert(id, run.key);
            }
        }
    });
    let view = cx.entity().downgrade();
    let area = area.on_a11y_action(Action::SetTextSelection, move |data, _, cx| {
        let Some(ActionData::SetTextSelection(selection)) = data else {
            return;
        };
        let offsets = {
            let state = cell.borrow();
            let offset = |position: &gpui::accesskit::TextPosition| {
                let key = state.ids.get(&position.node)?;
                state.text.as_ref()?.offset(*key, position.character_index)
            };
            offset(&selection.anchor).zip(offset(&selection.focus))
        };
        if let Some((anchor, focus)) = offsets {
            (view.update(cx, |view, cx| view.select_from_a11y(anchor, focus, cx))).ok();
        }
    });
    match focused {
        true => area.aria_active_descendant(),
        false => area,
    }
}

pub(crate) struct EditorElement {
    view: Entity<EditorView>,
}

impl EditorElement {
    pub(crate) fn new(view: Entity<EditorView>) -> Self {
        Self { view }
    }
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<FrameLayout>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<FrameLayout> {
        let started = Instant::now();
        let theme = &self.view.read(cx).theme;
        let font = theme.font();
        let font_size = theme.font_size;
        let line_height = (font_size * theme.line_height).round();
        let line_height_f32: f32 = line_height.into();
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&font);
        let em: f32 = text_system
            .em_advance(font_id, font_size)
            .unwrap_or(font_size * 0.6)
            .into();

        // Soft wrap fills the text area, less the minimap's room at the
        // right or the left, where the frame starts after it; catch the rows
        // up with any edits.
        let minimap_options = self.view.read(cx).minimap;
        let shared: f32 = bounds.size.width.into();
        let minimap_width = minimap::width(minimap_options.as_ref(), shared, em);
        let width = shared - minimap_width;
        let frame_left = minimap::frame_left(minimap_options.as_ref(), minimap_width);
        let origin = bounds.origin + point(px(frame_left), px(0.));
        self.view.update(cx, |view, cx| {
            // The text moves out from under a popover, shown or waiting,
            // at the caret or the pointer, as a scroll moves it: it goes.
            let last = view.layout.as_ref().map(|layout| layout.frame_left);
            if last.is_some_and(|last| last != frame_left) {
                view.set_hover(None, cx);
                view.hide_popover(cx);
            }
        });
        let annotation_width = self.view.update(cx, |view, cx| {
            // Caught up with edits made through another view of the buffer,
            // so the gutter wraps and paints for the same rows.
            view.model.sync_display();
            let rows = view.model.text().row_count();
            let digits = layout::Gutter::reserved_digits(rows);
            view.gutter_digits = view.gutter_digits.max(digits);
            let annotation_width =
                view.annotation_width(&text_system, &font, font_id, font_size, em);
            // Less any room the view keeps for text after a line.
            let wrap = match view.gutter {
                true => {
                    let gutter = gutter_columns(font_size.into(), view.gutter_digits);
                    layout::wrap_width_with_gutter(width, rows, em, &gutter, annotation_width)
                }
                false => layout::wrap_width_without_gutter(width, em),
            } - view.wrap_reserve * em;
            let wrap = view.wrap_limit(wrap, em);
            view.model.fit_wrap_width(wrap.max(em));
            view.model.sync_display();
            view.sync_visual();
            view.sync_yank_flash();
            view.sync_substitute_preview();
            view.sync_inlay_hints();
            view.sync_color_swatches();
            view.sync_virtual_padding();
            view.sync_peer_cursors();
            // Caught up with edits made through another view of the buffer:
            // count them.
            view.sync_find(cx);
            view.resolved_annotations();
            annotation_width
        });
        let mut proposal_texts = self.view.update(cx, |view, _| {
            let layout = view.layout.as_mut();
            layout.map(|layout| mem::take(&mut layout.proposal_texts))
        });
        let proposal_texts = proposal_texts.get_or_insert_default();
        let hunks = proposal::hunks(self.view.read(cx), proposal_texts);
        let ghost = ghost_text::shown(self.view.read(cx));
        let lenses = host_blocks::lenses(self.view.read(cx));
        // Wrap a slice of what's pending around the top of the viewport,
        // keeping the text at the top where it is unless the caret is about
        // to be scrolled into view, and ask for another frame to continue.
        // Long rows' indexes stay valid while the font and tab size do.
        let tab_size = self.view.read(cx).model.tab_size();
        let carried = self.view.update(cx, |view, _| {
            let layout = view.layout.as_mut()?;
            let widths = &layout.glyph_widths;
            (widths.font_id == font_id
                && widths.font_size == font_size
                && layout.tab_size == tab_size)
                .then(|| (mem::take(&mut layout.long_rows), widths.clone()))
        });
        let (mut long_rows, mut glyph_widths) = carried.unwrap_or_else(|| {
            let widths = GlyphWidths::new(cx.text_system().clone(), &font, font_size);
            (LongRows::default(), widths)
        });
        // A glide (`EditorView::glide_scroll`): one a command asked for
        // starts from where the view was presented; one under way lays this
        // frame out where it has got to, unless something scrolled the view
        // since the last frame or asks to: a jump, the caret to reveal, the
        // wheel, the host. An edit since the last frame, or the host placing
        // the view, scrolls at once.
        let (mut glide_from, mut gliding) = self.view.update(cx, |view, cx| {
            view.glide_keyed = false;
            let version = view.model.snapshot().version();
            let edited = (view.layout.as_ref()).is_none_or(|layout| layout.version != version);
            let asked = view.glide_from.is_some()
                || view.autoscroll
                || view.sticky_reveal.is_some()
                || view.reveal_near_top
                || view.reveal_hunk.is_some();
            let host_placed = view.host_top_holds();
            // A scroll asked for since supersedes a reveal kept while rows
            // wrap, as the host placing the view does.
            view.reveal_while_wrapping &= !asked && !host_placed;
            let glide_from = (view.glide_from.take()).filter(|_| !edited && !host_placed);
            let glide = view.glide.take();
            let mut glide = glide.filter(|glide| !asked && glide.presented == view.scroll);
            if let Some(glide_now) = glide {
                let at = glide_now.sample(window, cx);
                view.scroll.y = px(at.value);
                if at.done {
                    // Rows a wrap moved since may have taken the caret out
                    // of view from the end: this frame brings it back, and
                    // so do the frames after while rows are still wrapped.
                    view.autoscroll |= glide_now.reveals && glide_now.moved;
                    view.reveal_while_wrapping |= glide_now.reveals;
                    glide = None;
                }
            }
            (glide_from.map(f32::from), glide)
        });
        // Whether a wrap slice moved where the glide asked for starts.
        let mut from_moved = false;
        let pending = self.view.update(cx, |view, _| {
            if !view.model.display().wrap_is_pending() {
                view.reveal_while_wrapping = false;
                return false;
            }
            // The scroll goes by screen rows, which the blocks before and
            // after the wrap place. A top inside a block keeps its place
            // above the display row below it. So do a glide's ends and where
            // one was asked to start from.
            let screen_top = f32::from(view.scroll.y) / line_height_f32;
            let blocks = block_map(view, &lenses, &hunks, ghost.as_ref());
            let display_top = blocks.to_display_top(screen_top);
            let in_block = screen_top - blocks.to_screen_top(display_top);
            let anchor = |y: f32| WrapAnchor::at(y, line_height_f32, view.model.display(), &blocks);
            let glide_anchors = gliding.map(|glide| (anchor(glide.from), anchor(glide.to)));
            let from_anchor = glide_from.map(anchor);
            let (pending, top) = view.model.wrap_pending_at(display_top);
            let blocks = block_map(view, &lenses, &hunks, ghost.as_ref());
            let place =
                |anchor: WrapAnchor| anchor.place(line_height_f32, view.model.display(), &blocks);
            if let (Some(glide), Some((from, to))) = (&mut gliding, glide_anchors) {
                (glide.from, glide.to) = (place(from), place(to));
                glide.moved = true;
            }
            glide_from = from_anchor.map(place);
            from_moved = glide_from.is_some();
            if !view.autoscroll {
                let top = blocks.to_screen_top(top) + in_block;
                view.scroll.y = px(top.max(0.) * line_height_f32);
            }
            // A caret a glide revealed, once it has ended: the slice may
            // have wrapped rows above it again, which the top kept its
            // place through, taking it out of view. This frame keeps it
            // in, from that top, until the rows are done or input ends it.
            if view.reveal_while_wrapping && gliding.is_none() && glide_from.is_none() {
                view.autoscroll = true;
            }
            pending
        });
        if pending {
            window.request_animation_frame();
        }
        // Sticky scroll's scopes, found as the frame settles and kept on the
        // view once it has.
        let mut sticky_cache = self.view.update(cx, |view, _| view.sticky_scopes.take());

        let view = self.view.read(cx);
        let host_top = view.host_top_holds();
        let theme = &view.theme;
        let model = &view.model;
        let selections = model.selections();
        let input = FrameInput {
            display: model.display(),
            tab_size,
            selections: &selections,
            // A search preview's match is revealed as the caret would be.
            primary_head: view
                .preview_reveal()
                .unwrap_or_else(|| model.primary_selection().head()),
            scroll: Vec2 {
                x: view.scroll.x.into(),
                y: view.scroll.y.into(),
            },
            autoscroll: view.autoscroll,
            width,
            height: bounds.size.height.into(),
            line_height: line_height.into(),
            em,
            styles: FrameStyles {
                text: SpanStyle::plain(theme.foreground),
                line_number: SpanStyle::plain(theme.gutter_foreground),
                active_line_number: SpanStyle::plain(theme.gutter_active_foreground),
            },
        };
        // A tree for another version (never expected) would misplace colours.
        let syntax = view
            .syntax
            .as_ref()
            .map(SyntaxDriver::syntax)
            .filter(|syntax| syntax.version() == model.snapshot().version());
        let server_folds = view.server_fold_ranges();
        let mut shaper = Shaper {
            text_system,
            font,
            font_size,
        };
        // What an input method is composing, drawn at its caret, or else
        // the ghost text's first line.
        let composition = view.composition();
        let inlay = composition.map(|(offset, composition)| layout::Inlay {
            offset,
            // An inlay is one line.
            text: composition.text.replace(['\n', '\r'], " "),
            style: SpanStyle::plain(theme.foreground),
        });
        let inlay = inlay.or_else(|| Some(plain_inlay(ghost_text::inlay(ghost.as_ref()?, view))));
        let blocks = block_map(view, &lenses, &hunks, ghost.as_ref());
        // A clicked sticky scroll header scrolls under the band its scopes
        // form, found once the syntax has parsed the text (the click may have
        // edited it): until then the view stays, and the parse landing draws
        // again.
        let revealed = (view.sticky_reveal.as_ref()).and_then(|header| {
            let row = crate::view::sticky_header_row(model, header);
            let cache = &mut sticky_cache;
            sticky_scroll::reveal_top(view, cache, &blocks, row, line_height_f32)
        });
        // A navigation jump puts its target near the top, the scroll margin
        // below the band its scopes form, unless it shows already: found
        // once the syntax has parsed the text, as the header's above.
        let revealed = revealed.or_else(|| {
            let cache = &mut sticky_cache;
            let (head, scroll_y) = (input.primary_head, input.scroll.y);
            let height = input.height;
            (view.reveal_near_top && !host_top).then(|| {
                sticky_scroll::near_top(
                    view,
                    cache,
                    &blocks,
                    head,
                    scroll_y,
                    line_height_f32,
                    height,
                )
            })?
        });
        // Until then the view stays where it is.
        let near_top_waits = view.reveal_near_top && !host_top && revealed.is_none();
        let mut input = match revealed {
            Some(top) => FrameInput {
                scroll: Vec2 {
                    x: input.scroll.x,
                    y: top,
                },
                autoscroll: false,
                ..input
            },
            None if near_top_waits => FrameInput {
                autoscroll: false,
                ..input
            },
            None => input,
        };
        let gutter = view.gutter;
        // The swatches' gaps after the hints, so a hint at a swatch's
        // offset comes first, and the padding after both; the hints'
        // indexes are the view's.
        // The design's UI small, which hints and lens rows are set in.
        let mut small = Shaper::ui_small(theme, shaper.text_system.clone(), cx);
        let space = glyph_widths.char_width(' ');
        let mut hints: Vec<_> = (crate::inlay_hints::inlays(view, &mut small, space).into_iter())
            .map(plain_inlay)
            .collect();
        let first_swatch = hints.len();
        hints.extend(crate::color_swatches::inlays(view).map(plain_inlay));
        // Then the padding, after the swatches at its offset.
        hints.extend(crate::virtual_padding::inlays(view).map(plain_inlay));
        let unnecessary = unnecessary_ranges(&model.diagnostics());
        // Deprecated code is struck as a `Strikethrough` decoration's is:
        // one line, however many say so.
        let deprecated = deprecated_ranges(&model.diagnostics());
        let queried = decorations::Queried::default();
        // The colours of the frame's `Foreground` decorations, found once
        // the frame's rows are known.
        let foreground: std::cell::RefCell<Vec<StyledSpan<SpanStyle>>> = Default::default();
        // And the text its `Strikethrough` decorations and deprecated
        // diagnostics strike through.
        let struck = std::cell::RefCell::new(deprecated.clone());
        let spans = |range: Range<usize>| {
            let spans = styled_highlights(
                syntax,
                theme,
                &unnecessary,
                &foreground.borrow(),
                range.clone(),
            );
            strike_spans(
                spans,
                &struck.borrow(),
                &range,
                SpanStyle::plain(theme.foreground),
            )
        };
        let columns = gutter_columns(font_size.into(), view.gutter_digits);
        // The text in its spans' faces; the rest below is in the plain one.
        let mut styled = StyledShaper::new(shaper.clone()).with_cursive(theme.cursive_font.clone());
        let mut lay_out = |input: &FrameInput<SpanStyle>| match gutter {
            true => layout::layout_frame_with_gutter_and_hints(
                input,
                &columns,
                annotation_width,
                &blocks,
                inlay.as_ref(),
                &hints,
                &mut styled,
                &mut long_rows,
                &mut glyph_widths,
                spans,
                |rows| fold_headers(syntax, server_folds.as_deref().map(Vec::as_slice), rows),
            ),
            false => layout::layout_frame_without_gutter_with_hints(
                input,
                &blocks,
                inlay.as_ref(),
                &hints,
                &mut styled,
                &mut long_rows,
                &mut glyph_widths,
                spans,
            ),
        };
        // A frame laid out, and again with the colours of the `Foreground`
        // decorations over its rows where they change the spans. The
        // providers are asked once for the rows' shown slices, as the
        // painted decorations then are.
        let mut settle = |input: &FrameInput<SpanStyle>| {
            let mut frame = lay_out(input);
            for _ in 0..2 {
                let decorations = queried.get(view, decorations::shown_runs(&frame.rows));
                let found = styled_foreground_spans(&decorations, theme);
                let found_struck = merged_ranges(struck_ranges(&decorations), &deprecated);
                if found == *foreground.borrow() && found_struck == *struck.borrow() {
                    break;
                }
                *foreground.borrow_mut() = found;
                *struck.borrow_mut() = found_struck;
                frame = lay_out(input);
            }
            frame
        };
        let mut frame = settle(&input);
        // The revealed header's caret comes into view across too, as
        // autoscroll brings it: a frame autoscrolled there gives the scroll
        // across, kept with the header's top.
        if let Some(top) = revealed {
            let across = settle(&FrameInput {
                autoscroll: true,
                styles: input.styles.clone(),
                ..input
            });
            if across.scroll.x != frame.scroll.x {
                frame = match across.scroll.y == top {
                    true => across,
                    false => settle(&FrameInput {
                        scroll: Vec2 {
                            x: across.scroll.x,
                            y: top,
                        },
                        styles: input.styles.clone(),
                        ..input
                    }),
                };
            }
            // Where the frame has it, so the blocks' widths below don't
            // scroll back to where the view was.
            input.scroll.x = frame.scroll.x;
        }
        // Next or previous hunk: its block comes into view too, though that
        // leaves the caret, at the hunk's start, out of it.
        let reveal = view.reveal_hunk.and_then(|id| {
            let top = frame.scroll.y / frame.line_height;
            let rows = frame.height / frame.line_height;
            proposal::reveal(&hunks, id, &frame.block_map, top, rows)
        });
        if let Some(top) = reveal {
            frame = settle(&FrameInput {
                scroll: Vec2 {
                    x: frame.scroll.x,
                    y: top * frame.line_height,
                },
                autoscroll: false,
                styles: input.styles.clone(),
                ..input
            });
        }
        // Autoscroll keeps the caret's row out from under sticky scroll's
        // band too, a row below it: settled again once, further up, short
        // of the bottom margin autoscroll keeps (fe-display's).
        // In a visual mode that's vim's cursor, painted where the model's
        // selection head isn't (a block's corner, or a grapheme before a
        // charwise head); a search preview's match is the caret meanwhile.
        let visual = (view.vim.as_ref())
            .filter(|vim| vim.mode_name().starts_with("visual"))
            .and_then(|vim| vim.visual_cursor(model));
        let band_head = (view.preview_reveal())
            .or(visual)
            .unwrap_or(input.primary_head);
        let caret_top = |frame: &Frame<Line>| {
            let line_height = frame.line_height;
            sticky_scroll::caret_top(view, &frame.block_map, band_head, line_height)
        };
        let wants_clear = (input.autoscroll || view.clear_band)
            && !view.band_spares_caret
            && reveal.is_none()
            && revealed.is_none()
            && !near_top_waits;
        let clear = wants_clear.then(|| {
            let (blocks, scroll_y) = (&frame.block_map, frame.scroll.y);
            let caret = caret_top(&frame);
            let cache = &mut sticky_cache;
            let (height, lines) = (frame.height, line_height_f32);
            let margin = match input.autoscroll {
                true => fe_display::scroll_margin(view.model.scroll_off(), lines, height),
                false => 0.,
            };
            sticky_scroll::clear_of_caret(
                view, cache, blocks, scroll_y, lines, caret, height, margin,
            )
        });
        // Asked again once the band is known, a parse later.
        let clear_later = matches!(clear, Some(Err(_)));
        let mut spares = view.band_spares_caret;
        if let Some(Ok(Some((top, spare)))) = clear {
            spares |= spare;
            if top != frame.scroll.y {
                frame = settle(&FrameInput {
                    scroll: Vec2 {
                        x: input.scroll.x,
                        y: top,
                    },
                    styles: input.styles.clone(),
                    ..input
                });
            }
        }
        // Where a command scrolled the frame: it starts a glide there from
        // where the view was, and this frame is laid out at the glide's
        // start. Settled (reduced motion, a screenshot, tests that leave
        // motion off), it's there already.
        // One that lands at once (settled, or no scroll at all) has revealed
        // the caret, as one that ends does, and keeps it in view while rows
        // are still being wrapped.
        let mut revealed_at_once = glide_from.is_some() && input.autoscroll;
        let glide_started = glide_from
            .filter(|from| *from != frame.scroll.y)
            .map(|from| crate::view::Glide::new(from, frame.scroll.y, input.autoscroll, cx))
            .and_then(|mut glide| {
                glide.moved = from_moved;
                let at = glide.sample(window, cx);
                if at.done {
                    return None;
                }
                revealed_at_once = false;
                frame = settle(&FrameInput {
                    scroll: Vec2 {
                        x: frame.scroll.x,
                        y: at.value,
                    },
                    autoscroll: false,
                    styles: input.styles.clone(),
                    ..input
                });
                Some(glide)
            });
        // Autoscroll keeps the buffer caret in view, which is before the
        // inlay. While composing, the composition's caret inside it stays in
        // view too, as far inside the edge as autoscroll keeps a caret: the
        // frame scrolls further, then shifts the rest of the way where layout
        // doesn't scroll so far. Wrapped rows don't scroll, and a long row's
        // limit leaves the inlay out.
        // Soft-wrapped rows that fit the view don't scroll.
        let wrap_fits = model
            .display()
            .wrap_width()
            .is_some_and(|width| width <= frame.width - frame.text_left);
        let caret = composition.map(|(_, composition)| composition.selected.end);
        let past_edge = |frame: &Frame<Line>| {
            // A text area narrower than the margin keeps the whole caret in
            // it.
            let text = frame.text_bounds();
            let caret_width = frame.cursors.first().map_or(2., |caret| caret.width);
            let margin = (em * 4.).clamp(caret_width, text.width.max(caret_width));
            let edge = text.x + text.width - margin;
            let x = inlay_x(frame, caret?)?;
            (x > edge).then_some(x - edge)
        };
        // The scroll to keep for the next frame, where this one shifts past it.
        let mut kept_scroll = None;
        if let Some(past) = past_edge(&frame) {
            if !wrap_fits {
                let scrolled = settle(&FrameInput {
                    scroll: Vec2 {
                        x: frame.scroll.x + past,
                        y: frame.scroll.y,
                    },
                    autoscroll: false,
                    ..input
                });
                // A long row's slice goes by buffer x, so scrolling a wide
                // composition's caret into view can leave the slice past the
                // composition's anchor, and the inlay out of the frame. Keep
                // the frame that has it, and shift it the rest of the way:
                // the next frame starts from the same scroll, not this one.
                if scrolled.inlay.is_some() {
                    frame = scrolled;
                } else {
                    kept_scroll = Some(frame.scroll);
                    // The other long rows' slices were shaped for the scroll
                    // this frame leaves; take theirs from the frame laid out
                    // for where it ends up, which is `past` further on.
                    let others = frame.rows.iter_mut().zip(scrolled.rows);
                    for (row, shaped) in others {
                        let long = row.slice.is_some() && row.expanded.inlay_range().is_none();
                        if long && row.row == shaped.row && row.start == shaped.start {
                            *row = shaped;
                        }
                    }
                }
            }
            if let Some(past) = past_edge(&frame) {
                shift_frame(&mut frame, past);
            }
        }
        // A text block's line, or a ghost text row, wider than the rows: the
        // view scrolls as far as it reaches too, where layout clamped short of it. Soft-wrapped
        // rows don't scroll, so then only the blocks' lines do.
        let mut host_x = frame.scroll.x;
        if kept_scroll.is_none() && !input.autoscroll {
            let host = host_blocks::widest(&frame, view, &mut shaper, &mut glyph_widths);
            let proposed = proposal::widest(
                &frame,
                &hunks,
                proposal_texts,
                view,
                &mut shaper,
                &mut glyph_widths,
            );
            let ghosted =
                ghost_text::widest(&frame, ghost.as_ref(), view, &mut shaper, &mut glyph_widths);
            let widest = host.max(proposed).max(ghosted);
            let text_width = f64::from(frame.width - frame.text_left);
            let reach = (widest - text_width + f64::from(em) * 4.).max(0.) as f32;
            let wanted = input.scroll.x.min(reach).max(0.);
            if wrap_fits {
                host_x = wanted;
                if wanted > 0. {
                    kept_scroll = Some(Vec2 {
                        x: wanted,
                        y: frame.scroll.y,
                    });
                }
            } else {
                let past = wanted - frame.scroll.x;
                if past > 0. {
                    shift_frame(&mut frame, past);
                }
                host_x = frame.scroll.x;
            }
        }
        let placed = host_blocks::layout(&frame, view, &mut shaper, &mut glyph_widths, host_x);
        let mut lens_rows =
            host_blocks::lens_layout(&frame, &lenses, view, &mut shaper, &mut small, cx);
        let mut proposals = proposal::layout(
            &frame,
            &hunks,
            proposal_texts,
            view,
            &mut shaper,
            &mut glyph_widths,
            host_x,
        );
        let ghost = ghost_text::layout(
            &frame,
            ghost.as_ref(),
            view,
            &mut shaper,
            &mut glyph_widths,
            host_x,
        );
        let inlay_hints = crate::inlay_hints::layout(&frame, view, &mut small, space);
        let color_swatches = crate::color_swatches::layout(&frame, view, first_swatch);
        let annotations = annotation_column::layout(&frame, view, &mut shaper, em);
        let composed = composition.map(|(offset, composition)| (offset, composition.text.clone()));
        let to_window = |rect: Rect| {
            Bounds::new(
                origin + point(px(rect.x), px(rect.y)),
                size(px(rect.width), px(rect.height)),
            )
        };
        let gutter_hitbox = window.insert_hitbox(
            to_window(Rect {
                x: frame.annotation_column.width,
                y: 0.,
                width: match gutter {
                    true => (frame.text_left - frame.annotation_column.width).max(0.),
                    false => 0.,
                },
                height: frame.height,
            }),
            HitboxBehavior::Normal,
        );
        let hovered = hovered_fold(
            &frame,
            origin,
            view,
            syntax,
            server_folds.as_deref().map(Vec::as_slice),
            window,
        );
        let clickable = frame
            .fold_click_areas()
            .map(|area| window.insert_hitbox(to_window(area.rect), HitboxBehavior::Normal))
            .collect();
        let text = window.insert_hitbox(to_window(frame.text_bounds()), HitboxBehavior::Normal);
        proposal::insert_hitboxes(&mut proposals, to_window, window);
        host_blocks::insert_lens_hitboxes(&mut lens_rows, to_window, window);

        // The band, which pins nothing at or below the caret's row after a
        // vim scroll or in a view too short to clear it.
        let (blocks, scroll_y) = (&frame.block_map, frame.scroll.y);
        let keep_above = sticky_scroll::keep_above(spares, scroll_y, caret_top(&frame));
        let scopes =
            sticky_scroll::scopes(view, &mut sticky_cache, blocks, scroll_y, line_height_f32)
                .unwrap_or_default();
        let pinned =
            sticky_scroll::pinned(view, &scopes, blocks, scroll_y, line_height_f32, keep_above);

        let reserved = host_blocks::reserved(&frame, view, to_window);

        let kept = kept_scroll.unwrap_or(frame.scroll);
        let scroll = point(px(kept.x), px(kept.y));
        self.view.update(cx, |view, cx| {
            view.reserved = reserved;
            // Scrolled to reveal the caret, say: what the popover was found
            // under has moved, and it isn't drawn from this frame on
            // ([`crate::hover::popover_layer`]).
            if view.scroll != scroll {
                view.hide_popover(cx);
            }
            view.scroll = scroll;
            view.glide = (glide_started.or(gliding)).map(|mut glide| {
                glide.presented = scroll;
                glide
            });
            view.reveal_while_wrapping |= revealed_at_once;
            view.autoscroll = false;
            view.clear_band = clear_later;
            view.band_spares_caret = spares;
            view.reveal_near_top = near_top_waits;
            if revealed.is_some() {
                view.sticky_reveal = None;
            } else if view.sticky_reveal.is_some() || near_top_waits {
                // The header's reveal, or a jump's, waits for a parse, and
                // glides then.
                view.glide_from = glide_from.map(px);
            }
            view.reveal_hunk = None;
            // A preview's match stays the caret the band clears until it's
            // known.
            if !clear_later {
                view.preview_revealed();
            }
            view.report_scroll_top(host_top, cx);
            view.sticky_scopes = sticky_cache;
        });
        let view = self.view.read(cx);
        let mut layout = FrameLayout {
            origin,
            frame_left,
            frame,
            long_rows,
            glyph_widths,
            tab_size,
            version: view.model.snapshot().version(),
            gutter: gutter_hitbox,
            hovered_fold: hovered,
            agent_runs: Vec::new(),
            drawn_gutter: DrawnGutter::default(),
            drawn_annotations: DrawnAnnotations::default(),
            clickable,
            text,
            annotation_column: annotations,
            annotation_hitbox: None,
            find_scope: Vec::new(),
            matches: Vec::new(),
            current_match: Vec::new(),
            match_current: false,
            highlight_ran_out: None,
            current_match_found: None,
            brackets: Vec::new(),
            jump: None,
            composition: composed,
            decorations: Decorations::default(),
            indent_guides: Vec::new(),
            rulers: Vec::new(),
            whitespace: Vec::new(),
            quick_scope: Vec::new(),
            host_blocks: placed,
            lens_rows,
            proposals,
            proposal_texts: mem::take(proposal_texts),
            ghost,
            inlay_hints,
            color_swatches,
            peer_cursors: Default::default(),
            minimap: None,
            sticky_scroll: None,
            prepaint_started: started,
            prepaint_took: Duration::ZERO,
        };
        let (column, entries) =
            annotation_column::insert_hitboxes(&layout.annotation_column, &layout, view, window);
        layout.annotation_hitbox = column;
        layout.clickable.extend(entries);
        layout.find_scope = find_scope_rects(&mut layout, view);
        // One search budget for the frame: the current match, then the
        // rows' matches.
        let mut deadline = search_deadline(view);
        let current = current_match(&mut layout, view, &mut deadline);
        layout.matches = match_rects(&mut layout, view, current.as_ref(), &mut deadline);
        layout.current_match = current_match_rects(&mut layout, view);
        layout.match_current = view.search_preview().is_some() || current.is_some();
        layout.brackets = bracket_rects(&mut layout, view);
        layout.jump = jump_layout(&mut layout, view);
        layout.decorations = Decorations::layout(&mut layout, view, &queried, em, window);
        // Without a gutter, its marks aren't drawn, nor can be clicked.
        if !gutter {
            (layout.decorations.placed)
                .retain(|placed| !matches!(placed.kind, DecorationKind::Gutter(_)));
            layout.decorations.dotted.clear();
        }
        layout.agent_runs = agent_lane_runs(
            annotation_column::agent_runs(&layout.frame, view),
            mem::take(&mut layout.decorations.dotted),
        );
        clear_bars_from_agent_runs(&mut layout);
        layout.indent_guides = indent_guides::layout(&mut layout, view, window);
        layout.rulers = rulers::layout(&mut layout, view, window);
        layout.whitespace = whitespace::layout(&layout, view);
        layout.quick_scope = quick_scope::layout(
            &mut layout,
            view,
            crate::vim::quick_scope_mode(cx),
            view.focus.is_focused(window),
        );
        let syntax = (view.syntax.as_ref().map(SyntaxDriver::syntax))
            .filter(|syntax| syntax.version() == view.model.snapshot().version());
        layout.minimap = match minimap_options {
            Some(options) => minimap::layout(
                &options,
                &layout,
                view,
                syntax,
                &unnecessary,
                shared,
                em,
                &self.view.downgrade(),
                window,
            ),
            None => {
                // Off, it drops its tiles from the atlas.
                view.minimap_cache.borrow_mut().release(window);
                None
            }
        };
        layout.sticky_scroll = sticky_scroll::layout(
            &mut layout,
            view,
            pinned,
            syntax,
            &unnecessary,
            &mut styled,
            em,
        );
        let fades = self
            .view
            .update(cx, |view, cx| peer_cursors::fades(view, window, cx));
        layout.peer_cursors =
            peer_cursors::layout(&mut layout, self.view.read(cx), &fades, em, window, cx);
        // Once every highlight query of the frame, the minimap's and the
        // band's too, has run: what they lacked loads, or another frame retries them.
        self.view
            .update(cx, |view, cx| view.load_injected_languages(cx));
        // A hand over each change mark, across the whole change lane.
        let lane = layout.bounds(layout.frame.change_lane);
        for placed in &layout.decorations.placed {
            if matches!(placed.kind, DecorationKind::Gutter(_)) {
                let hitbox = Bounds::new(
                    point(lane.origin.x, placed.bounds.origin.y),
                    size(lane.size.width, placed.bounds.size.height),
                );
                layout
                    .clickable
                    .push(window.insert_hitbox(hitbox, HitboxBehavior::Normal));
            }
        }
        // Over every other hit area the band covers.
        sticky_scroll::insert_hitboxes(&mut layout, window);
        // The completion menu goes by its word's start in this frame, which
        // the view doesn't hold until paint.
        let word = self.view.read(cx).completion_word_start();
        let word = word.and_then(|start| layout.caret_bounds(start));
        let (viewport, line_height) = (window.viewport_size(), px(layout.frame.line_height));
        self.view.update(cx, |view, cx| {
            view.place_completion(word, viewport, line_height, cx)
        });
        // Signature help goes by the caret, within the editor.
        let caret = self.view.read(cx).signature_help_caret();
        let caret = caret.and_then(|caret| layout.caret_bounds(caret));
        self.view
            .update(cx, |view, _| view.anchor_signature_help(caret, bounds));
        let overlay = overlay_origin(&layout, self.view.read(cx));
        self.view.update(cx, |view, _| {
            view.place_overlay(overlay.map(|at| (at, bounds)))
        });
        // The text a screen reader is given, which the text area's node
        // reads once this element has prepainted.
        let view = self.view.read(cx);
        let a11y = window
            .is_a11y_active()
            .then(|| build_a11y_text(&mut layout, view, window.scale_factor()));
        view.a11y_text.borrow_mut().text = a11y;
        let targets = breakpoint_targets(&layout, view);
        let lane_glyphs = crate::view::lane_glyphs::lane_glyph_targets(&layout, view);
        // The lens items, for the view's accessibility layer after this
        // element.
        let mut lens_targets = host_blocks::lens_targets(&layout.lens_rows);
        // And the host's text block lines, read in place, in reading order.
        lens_targets.extend(host_blocks::line_targets(&layout, view));
        lens_targets.sort_by(|a, b| {
            let at = |target: &crate::lens::LensTarget| (target.bounds.top(), target.bounds.left());
            at(a)
                .partial_cmp(&at(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.view.update(cx, |view, _| {
            view.breakpoints.targets = targets;
            view.lane_glyphs.targets = lane_glyphs;
            view.lens_targets = lens_targets;
        });
        layout.prepaint_took = started.elapsed();
        Some(layout)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Option<FrameLayout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let started = Instant::now();
        let view = self.view.read(cx);
        let theme = view.theme.clone();
        let focus = view.focus.clone();
        let accepts_text = view.accepts_text();
        let column_hovered = view.fold_column_hovered;
        let (minimap_hover, minimap_dragged) = (view.minimap_hover, view.minimap_dragging());
        let mut layout = layout.take().expect("prepaint ran");
        let shape = view.caret_shape();
        let block = shape != CaretShape::Bar;
        let focused = focus.is_focused(window);
        // Not in an inactive window: modifiers released in another app, as
        // after cmd-tab, never reach it.
        let hover_shown = window.is_window_active();
        let hover = hover_shown.then(|| view.hover_range()).flatten();
        let underlines = hover.as_ref().map_or_else(Vec::new, |range| {
            underlines(&mut layout, range, theme.foreground)
        });
        let mut carets: Vec<_> = match focused {
            false => Vec::new(),
            true if block => {
                let text = view.model.text();
                // In a visual mode the block is the vim cursor, which for a
                // forward charwise selection is a grapheme before the head.
                let visual = view
                    .vim
                    .as_ref()
                    .filter(|vim| vim.mode_name().starts_with("visual"))
                    .and_then(|vim| vim.visual_cursor(&view.model));
                let heads: Vec<usize> = match visual {
                    Some(cursor) => vec![cursor],
                    None => view
                        .model
                        .selections()
                        .into_iter()
                        .map(|s| s.head())
                        .collect(),
                };
                let mut carets = block_carets(&mut layout, text, heads.into_iter());
                // Composing in replace mode, the primary caret is the
                // composition's: under the grapheme after its caret.
                let composing = view
                    .composition()
                    .filter(|_| shape == CaretShape::Underline);
                if let Some((at, composition)) = composing
                    && let Some(primary) = block_rect(&mut layout, text, at)
                    && let Some(caret) = composition_block(
                        &mut layout,
                        text,
                        at,
                        &composition.text,
                        composition.selected.end,
                    )
                {
                    let primary = layout.bounds(primary);
                    carets.retain(|caret| caret.origin != primary.origin);
                    carets.push(caret);
                }
                match shape {
                    // Replace and operator-pending mode's: a bar under the
                    // grapheme the block covers (§9 item 7).
                    CaretShape::Underline => (carets.into_iter())
                        .map(|block| {
                            let height = px(UNDERLINE_HEIGHT).min(block.size.height);
                            Bounds::new(
                                point(block.origin.x, block.bottom() - height),
                                size(block.size.width, height),
                            )
                        })
                        .collect(),
                    _ => carets,
                }
            }
            true => {
                let mut carets: Vec<_> = (layout.frame.cursors.iter())
                    .map(|&cursor| layout.bounds(cursor))
                    .collect();
                // Carets a press left at an edge of padding, drawn there
                // (none while composing, whose caret is its own).
                for (offset, columns, edge) in view.padding_edges() {
                    if let Some(before) = layout.caret_bounds(offset)
                        && let Some(at) = layout.padding_caret(offset, columns, edge)
                        && let Some(caret) = carets.iter_mut().find(|caret| {
                            caret.origin.y == before.origin.y
                                && (caret.origin.x - before.origin.x).abs() < px(0.5)
                        })
                    {
                        *caret = at;
                    }
                }
                // Composing, the primary caret is the composition's.
                if let Some((at, composition)) = view.composition()
                    && let Some(primary) = layout.caret_bounds(at)
                    && let end = composition.selected.end
                    && let Some(caret) = layout.inlay_bounds(end..end)
                {
                    // A frame shifted for the composition may round it.
                    let near = |caret: &Bounds<Pixels>| {
                        caret.origin.y == primary.origin.y
                            && (caret.origin.x - primary.origin.x).abs() < px(0.5)
                    };
                    carets.retain(|caret| !near(caret));
                    carets.push(Bounds::new(caret.origin, primary.size));
                }
                carets
            }
        };
        // A lone caret glides to where it moved (`editor.smooth_caret`).
        let mut caret_glide = view.caret_glide;
        let lone = (carets.len() == 1 && view.composition().is_none())
            .then(|| view.model.selections())
            .filter(|selections| selections.len() == 1 && selections[0].range.is_empty())
            .map(|selections| {
                let (caret, scroll) = (carets[0], layout.frame.scroll);
                let to_frame = layout.to_frame(caret.origin);
                let rect = Rect {
                    x: to_frame.x + scroll.x,
                    y: to_frame.y + scroll.y,
                    width: caret.size.width.into(),
                    height: caret.size.height.into(),
                };
                crate::view::PresentedCaret {
                    rect,
                    target: rect,
                    head: selections[0].head(),
                    version: layout.version,
                    shape,
                }
            });
        // A screen away: the text area across, its visible rows down.
        let reach = (
            layout.frame.text_bounds().width,
            layout.frame.visible_rows() as f32 * layout.frame.line_height,
        );
        let laid_out = lone.map(|caret| caret.target);
        let presented = caret_glide.present(lone, view.smooth_caret, reach, window, cx);
        // Gliding, it's painted where the glide has got to; landed, where
        // it's laid out, exactly.
        if let Some(rect) = presented.filter(|&rect| Some(rect) != laid_out) {
            let scroll = layout.frame.scroll;
            carets[0] = layout.bounds(Rect {
                x: rect.x - scroll.x,
                y: rect.y - scroll.y,
                ..rect
            });
        }
        caret_glide.painted(presented.map(|_| carets[0]));
        // Composed text is underlined in the text colour; ghost text isn't.
        let composed = layout.composition.is_some();
        let composition_underline = layout.frame.inlay.filter(|_| composed).map(|inlay| {
            let thickness = COMPOSITION_UNDERLINE;
            layout.bounds(Rect {
                y: inlay.y + inlay.height - thickness,
                height: thickness,
                ..inlay
            })
        });
        let selections = selection_rects(&mut layout, view);
        let find_scope = mem::take(&mut layout.find_scope);
        let matches = mem::take(&mut layout.matches);
        let current_match = mem::take(&mut layout.current_match);
        let brackets = mem::take(&mut layout.brackets);
        // What's struck, for tests: drawn with the text, not here.
        #[cfg(test)]
        let strikes = struck_boxes(&layout);
        let (squiggles, mut marks, inline_diagnostics) = {
            let diagnostics = view.model.diagnostics();
            let (squiggles, marks) =
                diagnostic_marks(&mut layout, view.model.text(), &diagnostics, &theme);
            let inline = crate::inline_diagnostics::layout(
                &mut layout,
                view.model.text(),
                &diagnostics,
                &theme,
                window,
            );
            (squiggles, marks, inline)
        };
        // The marks go in the gutter.
        if !view.gutter {
            marks.clear();
        }
        // The host's glyph takes its row's dot.
        let glyph = view
            .gutter
            .then(|| gutter_glyph(&mut layout, view))
            .flatten();
        if let Some((row, ..)) = glyph {
            marks.retain(|&(mark, ..)| mark != row);
        }
        let jump = layout.jump.as_ref().map(|jump| {
            let labels: Vec<_> = (jump.labels.iter())
                .map(|label| (layout.bounds(label.rect), label.text.clone(), label.state))
                .collect();
            (
                jump.backdrop.map(|backdrop| layout.bounds(backdrop)),
                labels,
            )
        });
        // The underline paints over the text, as the bar does.
        let block = shape == CaretShape::Block;
        // Over a backdrop, so it isn't dimmed; under the text otherwise.
        let block_on_top = block
            && jump
                .as_ref()
                .is_some_and(|(backdrop, _)| backdrop.is_some());
        #[cfg(test)]
        JUMP_PAINTS.with(|paints| paints.borrow_mut().clear());
        let frame = &layout.frame;
        let line_height = px(frame.line_height);
        let mut drawn_bar_carets = Vec::new();
        #[cfg(test)]
        let mut painted = Vec::new();
        #[cfg(test)]
        let mut painted_selections = Vec::new();
        #[cfg(test)]
        let mut painted_find_scope = Vec::new();
        #[cfg(test)]
        let mut painted_matches = Vec::new();
        #[cfg(test)]
        let mut painted_current_match = Vec::new();
        #[cfg(test)]
        let mut painted_chevrons = Vec::new();
        let mut drawn_chevrons = Vec::new();
        let agent_dots = agent_lane_dots(&layout, window);
        let closing = closing_chevron(&layout, view.model.text());
        #[cfg(test)]
        let mut painted_brackets = Vec::new();
        #[cfg(test)]
        let mut painted_blocks = Vec::new();
        #[cfg(test)]
        let mut painted_annotations = Vec::new();
        let mut proposal_buttons = Vec::new();
        let mut lens_rows = Vec::new();
        #[cfg(test)]
        let mut painted_proposals = Vec::new();
        #[cfg(test)]
        let mut painted_ghost = None;
        let mut inlay_hints_bounds = Vec::new();
        #[cfg(test)]
        let mut painted_inlay_hints = Vec::new();
        let mut drawn = DrawnAnnotations::default();
        let number_tile = number_tile(&layout, view, column_hovered, window);
        let tile_row = number_tile.as_ref().map(|(row, _, _)| *row);
        let drawn_breakpoints = breakpoint_glyphs(&layout, view, tile_row);
        let drawn_lane_glyphs = lane_glyphs(view);
        // The debugger's glyphs are in their own lane: every number draws.
        let drawn_numbers: Vec<u32> = (layout.frame.line_numbers.iter())
            .filter_map(|(origin, _)| number_row(&layout.frame, view.model.text(), origin.y))
            .collect();
        let band_edges: Vec<(Bounds<Pixels>, Hsla)> = (layout.decorations.band_edges(view.gutter))
            .into_iter()
            .map(|(edge, tint)| (edge, band_edge_color(&theme, tint, cx)))
            .collect();
        #[cfg(test)]
        let mut painted_swatches = Vec::new();

        // In vim's normal mode nothing types: neither keys nor an input
        // method insert text.
        if accepts_text {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }
        // An annotation popover whose column is no longer under the still
        // pointer (the editor moved, or the column went) is reconciled.
        if view.popover_shows_annotation() {
            let position = window.mouse_position();
            let over = layout
                .annotation_hitbox
                .as_ref()
                .is_some_and(|column| column.is_hovered_at(position, window));
            if !over {
                let handle = self.view.clone();
                window.defer(cx, move |window, cx| {
                    handle.update(cx, |view, cx| pointer_still(view, window, cx));
                });
            }
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, theme.background));
            if self.view.read(cx).paints_cursor_line() {
                for &line in &frame.active_lines {
                    window.paint_quad(fill(layout.bounds(line), theme.active_line));
                }
            }
            // An agent's rows, under the bands of its proposals' old rows.
            window.with_content_mask(
                Some(ContentMask {
                    bounds: layout.bounds(frame.text_bounds()),
                }),
                |window| layout.decorations.paint(Layer::AgentRows, window, cx),
            );
            proposal::paint_bands(&layout.proposals, &layout, window);
            let text_bounds = layout.bounds(frame.text_bounds());
            window.with_content_mask(
                Some(ContentMask {
                    bounds: text_bounds,
                }),
                |window| {
                    // Under the foreground of blocks, lenses and proposals.
                    rulers::paint(&layout.rulers, theme.ruler, window);
                    host_blocks::paint(
                        &layout.host_blocks,
                        &layout,
                        &theme,
                        window,
                        cx,
                        #[cfg(test)]
                        &mut painted_blocks,
                    );
                    host_blocks::paint_lenses(
                        &layout.lens_rows,
                        &layout,
                        window,
                        cx,
                        &mut lens_rows,
                        &mut drawn.lenses,
                    );
                    proposal::paint(
                        &layout.proposals,
                        &layout,
                        window,
                        cx,
                        &mut proposal_buttons,
                        #[cfg(test)]
                        &mut painted_proposals,
                    );
                    layout.decorations.paint(Layer::Backgrounds, window, cx);
                    indent_guides::paint(&layout.indent_guides, window);
                    // Under the matches in it.
                    for &band in &find_scope {
                        let band = layout.bounds(band);
                        window.paint_quad(fill(band, find_scope_color(&theme)));
                        #[cfg(test)]
                        {
                            painted_find_scope.push(band);
                            decorations::note("find scope");
                        }
                    }
                    // The others under the selection, which stays visible
                    // over them.
                    let (current_color, others) = match_colors(&theme, layout.match_current);
                    for &(found, current) in &matches {
                        let found = layout.bounds(found);
                        // In order, the current one too, painted below.
                        #[cfg(test)]
                        if found.intersects(&text_bounds) {
                            painted_matches.push(found);
                            decorations::note("matches");
                        }
                        if current {
                            continue;
                        }
                        window.paint_quad(fill(found, others).corner_radii(MATCH_RADIUS));
                        drawn.matches.push((found, others));
                    }
                    // Other people's, under the view's own.
                    peer_cursors::paint_selections(&layout.peer_cursors, &layout, window);
                    for &selection in &selections {
                        let selection = layout.bounds(selection);
                        window.paint_quad(fill(selection, theme.selection));
                        #[cfg(test)]
                        painted_selections.push(selection);
                        #[cfg(test)]
                        decorations::note("selection");
                    }
                    // The current match over the selection, which is the
                    // find bar's current match: a search line's preview, or
                    // the match selected or at the caret.
                    let current = (matches.iter())
                        .filter(|&&(_, current)| current)
                        .map(|&(found, _)| (found, false))
                        .chain(current_match.iter().map(|&found| (found, true)));
                    for (found, previewed) in current {
                        let found = layout.bounds(found);
                        window.paint_quad(fill(found, current_color).corner_radii(MATCH_RADIUS));
                        drawn.current_match.push((found, current_color));
                        #[cfg(test)]
                        if previewed {
                            painted_current_match.push(found);
                        }
                        #[cfg(not(test))]
                        let _ = previewed;
                    }
                    for &bracket in &brackets {
                        let bracket = layout.bounds(bracket);
                        window.paint_quad(outline(
                            bracket,
                            theme.cursor.opacity(0.5),
                            BorderStyle::Solid,
                        ));
                        #[cfg(test)]
                        painted_brackets.push(bracket);
                    }
                    // Under the text, so the glyph stays readable.
                    if block && !block_on_top {
                        for &caret in &carets {
                            window.paint_quad(fill(caret, theme.cursor.opacity(BLOCK_ALPHA)));
                            #[cfg(test)]
                            painted.push(caret);
                        }
                    }
                    for row in &frame.rows {
                        let origin = layout.to_window(frame.line_origin(row));
                        row.line.paint(origin, line_height, window, cx);
                    }
                    whitespace::paint(
                        &layout.whitespace,
                        theme.whitespace,
                        theme.font_size,
                        window,
                    );
                    quick_scope::paint(&layout.quick_scope, window);
                    ghost_text::paint(
                        &layout.ghost,
                        &layout,
                        window,
                        cx,
                        #[cfg(test)]
                        &mut painted_ghost,
                    );
                    crate::inlay_hints::paint(
                        &layout.inlay_hints,
                        &layout,
                        &theme,
                        window,
                        cx,
                        &mut inlay_hints_bounds,
                        &mut drawn.inlay_hints,
                        #[cfg(test)]
                        &mut painted_inlay_hints,
                    );
                    crate::color_swatches::paint(
                        &layout.color_swatches,
                        &layout,
                        &theme,
                        window,
                        #[cfg(test)]
                        &mut painted_swatches,
                    );
                    crate::inline_diagnostics::paint(
                        &inline_diagnostics.shown,
                        line_height,
                        window,
                        cx,
                    );
                    #[cfg(test)]
                    decorations::note("text");
                    for marker in &frame.fold_markers {
                        let rect = marker.rect;
                        let origin = layout.to_window(Vec2 {
                            x: rect.x,
                            y: rect.y,
                        });
                        marker.line.paint(origin, line_height, window, cx);
                    }
                    for (squiggle, style) in &squiggles {
                        window.paint_underline(squiggle.origin, squiggle.size.width, style);
                    }
                    layout.decorations.paint(Layer::Underlines, window, cx);
                    layout.decorations.paint(Layer::AfterLine, window, cx);
                    for &(underline, color) in &underlines {
                        window.paint_quad(fill(underline, color));
                    }
                    if let Some(underline) = composition_underline {
                        window.paint_quad(fill(underline, theme.foreground));
                    }
                    // Other people's carets and flags, under the view's own
                    // caret.
                    peer_cursors::paint_carets(&layout.peer_cursors, &layout, window, cx);
                    if let Some((backdrop, labels)) = &jump {
                        paint_jump(*backdrop, labels, &theme, window, cx);
                    }
                    if block_on_top {
                        for &caret in &carets {
                            window.paint_quad(fill(caret, theme.cursor.opacity(BLOCK_ALPHA)));
                            #[cfg(test)]
                            painted.push(caret);
                            #[cfg(test)]
                            JUMP_PAINTS.with(|paints| {
                                paints
                                    .borrow_mut()
                                    .push(JumpPaint::BlockCaret { bounds: caret })
                            });
                        }
                    }
                    if !block {
                        for &caret in &carets {
                            window.paint_quad(fill(caret, theme.cursor));
                            drawn_bar_carets.push(caret);
                            #[cfg(test)]
                            painted.push(caret);
                        }
                    }
                },
            );
            annotation_column::paint(
                &layout.annotation_column,
                &layout,
                window,
                cx,
                #[cfg(test)]
                &mut painted_annotations,
            );
            // With the debugger's handlers, the hovered row's number on the
            // hover tile.
            if let Some((_, tile, color)) = number_tile {
                let radius = tile.size.height * NUMBER_TILE_RADIUS;
                window.paint_quad(fill(tile, color).corner_radii(radius));
            }
            for (origin, number) in &frame.line_numbers {
                number.paint(layout.to_window(*origin), line_height, window, cx);
            }
            // In the lane, a frame's arrow over its row's breakpoint.
            for drawn in &drawn_breakpoints {
                paint_breakpoint(drawn, theme.font_size, window);
            }
            // And the host's glyphs, on rows with neither.
            for drawn in &drawn_lane_glyphs {
                paint_lane_glyph(drawn, window);
            }
            for &(_, mark, color) in &marks {
                window.paint_quad(fill(mark, color).corner_radii(mark.size.width / 2.));
            }
            if let Some((_, bounds, kind)) = glyph {
                paint_lightbulb(bounds, kind, window);
            }
            layout.decorations.paint(Layer::Gutter, window, cx);
            paint_agent_lane(&agent_dots, agent_lane_color(&theme), window);
            for &(edge, color) in &band_edges {
                window.paint_quad(fill(edge, color));
            }
            // Folded rows' chevrons always show; the rest only while the
            // pointer is in the gutter. The hovered one is at full strength
            // on a tile, and its fold's closing row has an up-chevron.
            let hovered = layout.hovered_fold.as_ref();
            for toggle in &frame.fold_toggles {
                if !toggle.folded && !column_hovered {
                    continue;
                }
                let chevron = layout.bounds(frame.chevron_box(toggle));
                let is_hovered = hovered.is_some_and(|fold| fold.row == toggle.buffer_row);
                let color = match is_hovered {
                    true => theme.gutter_active_foreground,
                    false => theme.gutter_foreground,
                };
                if is_hovered {
                    let radius = chevron.size.width * HOVER_TILE_RADIUS;
                    window.paint_quad(fill(chevron, theme.fold_hover).corner_radii(radius));
                }
                let kind = match toggle.folded {
                    true => ChevronKind::Folded,
                    false => ChevronKind::Open,
                };
                paint_chevron(chevron, kind, color, window);
                #[cfg(test)]
                painted_chevrons.push((toggle.buffer_row, toggle.folded, chevron));
                drawn_chevrons.push(DrawnChevron {
                    row: toggle.buffer_row,
                    kind,
                    hovered: is_hovered,
                    bounds: chevron,
                    color,
                });
            }
            if let Some((row, bounds)) = closing {
                let color = theme.gutter_active_foreground;
                paint_chevron(bounds, ChevronKind::Closing, color, window);
                drawn_chevrons.push(DrawnChevron {
                    row,
                    kind: ChevronKind::Closing,
                    hovered: false,
                    bounds,
                    color,
                });
            }
            // Over the text and the gutter, beside the minimap.
            sticky_scroll::paint(&layout, &theme, window, cx);
            minimap::paint(&layout, &theme, minimap_hover, minimap_dragged, window);
        });
        layout.drawn_gutter = drawn_gutter(&layout, &theme, &marks, agent_dots, drawn_chevrons);
        layout.drawn_gutter.breakpoints = drawn_breakpoints;
        layout.drawn_gutter.lane_glyphs = drawn_lane_glyphs;
        layout.drawn_gutter.numbers = drawn_numbers;
        layout.drawn_gutter.number_tile = number_tile;
        layout.drawn_gutter.band_edges = band_edges;
        layout.drawn_gutter.glyph = glyph.map(|(row, bounds, _)| (row, bounds));
        drawn.inline_diagnostics = inline_diagnostics.drawn();
        for placed in &layout.decorations.placed {
            match &placed.kind {
                DecorationKind::Highlight => drawn.highlights.push((placed.bounds, placed.color)),
                DecorationKind::Underline { wavy } => {
                    drawn.underlines.push((placed.bounds, placed.color, *wavy));
                }
                DecorationKind::SyntaxUnderline(_) => {
                    drawn.underlines.push((placed.bounds, placed.color, false));
                }
                _ => {}
            }
        }
        for (squiggle, style) in &squiggles {
            let color = style.color.unwrap_or(theme.foreground);
            drawn.underlines.push((*squiggle, color, style.wavy));
        }
        layout.drawn_annotations = drawn;
        #[cfg(test)]
        let painted_minimap = minimap::painted(&layout, &theme, minimap_hover, minimap_dragged);
        #[cfg(test)]
        let painted_sticky_scroll = sticky_scroll::painted(&layout, &theme, window);
        for hitbox in &layout.clickable {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        if hover.is_some() {
            window.set_cursor_style(CursorStyle::PointingHand, &layout.text);
        }
        // Window-wide, so leaving the editor for another part of the window
        // clears the flag too. Every event that places the pointer counts,
        // not just moves: a window can move under a still pointer and then
        // be clicked or scrolled.
        let hitbox = layout.gutter.clone();
        let view = self.view.downgrade();
        on_pointer_event::<MouseMoveEvent>(&view, &hitbox, window);
        on_pointer_event::<MouseDownEvent>(&view, &hitbox, window);
        on_pointer_event::<MouseUpEvent>(&view, &hitbox, window);
        on_pointer_event::<ScrollWheelEvent>(&view, &hitbox, window);
        on_pointer_event::<PinchEvent>(&view, &hitbox, window);
        {
            let view = view.clone();
            window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    let id = window.window_handle().window_id();
                    cx.default_global::<PointerOutside>().0.insert(id);
                    set_gutter_hovered(&view, None, cx);
                    view.update(cx, |view, cx| {
                        view.set_hover(None, cx);
                        view.hide_popover(cx);
                    })
                    .ok();
                }
            });
        }
        // Window-wide too, so moving off the text anywhere clears the hover
        // range and the popover. Only moves find them: a scroll clears
        // them, and a click leaves them be.
        {
            let (view, text) = (view.clone(), layout.text.clone());
            let column = layout.annotation_hitbox.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    view.update(cx, |view, cx| {
                        let (position, modifiers) = (event.position, &event.modifiers);
                        pointer_moved(
                            view,
                            position,
                            modifiers,
                            &text,
                            column.as_ref(),
                            window,
                            cx,
                        );
                    })
                    .ok();
                }
            });
        }
        add_hover_editor(&view, window, cx);
        let peer_hovered = self.view.read(cx).peer_cursors.hovered.is_some();
        peer_cursors::listen(&view, &layout.peer_cursors, peer_hovered, window, cx);
        minimap::listen(&view, &layout, window, cx);
        sticky_scroll::listen(&view, &layout, window);
        // Once this frame is the rendered one, check the column against the
        // still pointer, so a column moving under or away from it (a dock
        // opening, the gutter widening) shows or hides the chevrons; and the
        // hover range, which may have moved from under it or come unbound.
        window.defer(cx, move |window, cx| {
            reconcile_fold_column(&view, &hitbox, window, cx);
            // GPUI's context stack reads the rendered frame, empty before
            // the first one.
            view.update(cx, |view, cx| {
                view.note_ancestors(window);
                view.reconcile_hover(window, cx);
            })
            .ok();
        });

        let painted_at = Instant::now();
        let timing = FrameTiming {
            prepaint_started: layout.prepaint_started,
            prepaint: layout.prepaint_took,
            paint: painted_at - started,
            painted_at,
        };
        self.view.update(cx, |view, _| {
            // Off or hidden, the minimap has no pointer over it.
            if layout.minimap.is_none() {
                view.minimap_hover = Default::default();
            }
            view.layout = Some(layout);
            view.scrolled_top = None;
            view.scrolled_display_top = None;
            view.viewport_height_changed();
            view.frame_timings.record(timing);
            view.drop_stale_hover(hover_shown);
            view.proposal_buttons = proposal_buttons;
            view.lens_rows = lens_rows;
            view.inlay_hints_bounds = inlay_hints_bounds;
            view.glyph_hit = glyph.map(|(_, bounds, _)| bounds);
            view.caret_glide = caret_glide;
            view.forget_moved_padding_edges();
            view.virtual_padding.drawn = drawn_bar_carets;
            #[cfg(test)]
            {
                view.painted_carets = painted;
                view.painted_selections = painted_selections;
                view.find.painted_scope = painted_find_scope;
                view.painted_matches = painted_matches;
                view.painted_current_match = painted_current_match;
                view.painted_chevrons = painted_chevrons;
                view.painted_brackets = painted_brackets;
                view.painted_blocks = painted_blocks;
                view.painted_annotations = painted_annotations;
                view.painted_proposals = painted_proposals;
                view.painted_ghost = painted_ghost;
                view.painted_inlay_hints = painted_inlay_hints;
                view.painted_swatches = painted_swatches;
                view.painted_inline_diagnostics = inline_diagnostics.painted();
                view.painted_minimap = painted_minimap;
                view.painted_sticky_scroll = painted_sticky_scroll;
                let underlines = underlines.iter().map(|&(bounds, _)| bounds).collect();
                view.painted_hover = (underlines, hover.is_some());
                view.painted_squiggles = squiggles;
                view.painted_strikes = strikes;
                view.painted_composition = composition_underline;
                view.painted_glyph = glyph.map(|(row, bounds, _)| (row, bounds));
                view.painted_marks = marks.iter().map(|&(row, _, color)| (row, color)).collect();
            }
        });
    }
}

/// The windows the pointer has left and not moved in since, as the editors'
/// listeners saw it. GPUI keeps the last position after the pointer leaves.
#[derive(Default)]
struct PointerOutside(HashSet<WindowId>);

impl Global for PointerOutside {}

/// The windows a pointer event has placed the pointer in. Until one does, a
/// window's pointer position is no event's (a headless or offscreen window
/// reports its corner), so the gutter isn't hovered.
#[derive(Default)]
struct PointerSeen(HashSet<WindowId>);

impl Global for PointerSeen {}

/// On each `E`, which places the pointer in the window, reconciles the
/// view's fold column hover with it.
fn on_pointer_event<E: MouseEvent>(
    view: &WeakEntity<EditorView>,
    column: &Hitbox,
    window: &mut Window,
) {
    let (view, column) = (view.clone(), column.clone());
    window.on_mouse_event(move |_: &E, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            let id = window.window_handle().window_id();
            cx.default_global::<PointerOutside>().0.remove(&id);
            cx.default_global::<PointerSeen>().0.insert(id);
            reconcile_fold_column(&view, &column, window, cx);
        }
    });
}

/// The editors drawn in each window, as weak handles, for
/// [`modifiers_changed`].
#[derive(Default)]
struct HoverEditors(HashMap<WindowId, Vec<WeakEntity<EditorView>>>);

impl Global for HoverEditors {}

/// Adds `view` to the editors drawn in `window`, dropping those released.
fn add_hover_editor(view: &WeakEntity<EditorView>, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let editors = cx.default_global::<HoverEditors>().0.entry(id).or_default();
    editors.retain(|editor| editor.upgrade().is_some());
    if !editors.iter().any(|editor| editor == view) {
        editors.push(view.clone());
    }
}

/// A modifier pressed or released, which GPUI tells only the focused
/// element's path: the focused editor passes it on to every editor drawn in
/// its window, as the pointer may be over another. While a control that
/// isn't an editor has focus, such as a panel, the host's root element
/// passes it on ([`EditorView::modifiers_changed`]); gpui-pre 0.3.7 has no
/// window-wide modifier listener. A release alone is also a keystroke,
/// which `crate::keymap` passes on from anywhere.
pub(crate) fn modifiers_changed(event: &ModifiersChangedEvent, window: &mut Window, cx: &mut App) {
    hover_with_modifiers(&event.modifiers, window, cx);
}

/// Finds every editor's hover range drawn in `window` again with
/// `modifiers` held. One no longer drawn finds no pointer over its text, so
/// it only clears its hover range.
pub(crate) fn hover_with_modifiers(modifiers: &gpui::Modifiers, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let editors = cx
        .try_global::<HoverEditors>()
        .and_then(|editors| editors.0.get(&id).cloned())
        .unwrap_or_default();
    for editor in editors.iter().filter_map(WeakEntity::upgrade) {
        editor.update(cx, |editor, cx| {
            editor.hover_at_pointer(modifiers, window, cx)
        });
    }
}

/// The pointer's window position, if it's over the text of the rendered
/// frame, uncovered, and hasn't left the window.
pub(crate) fn pointer_over_text(
    layout: &FrameLayout,
    window: &Window,
    cx: &App,
) -> Option<Point<Pixels>> {
    let id = window.window_handle().window_id();
    let outside = cx
        .try_global::<PointerOutside>()
        .is_some_and(|outside| outside.0.contains(&id));
    let position = window.mouse_position();
    (!outside && layout.text.is_hovered_at(position, window)).then_some(position)
}

/// The pointer moved to `position`, with `modifiers` held: finds the hover
/// range and the popover for what's there, over `text` or the annotation
/// `column`. Over the popover itself, there's no hover range, and the
/// popover stays.
fn pointer_moved(
    view: &mut EditorView,
    position: Point<Pixels>,
    modifiers: &Modifiers,
    text: &Hitbox,
    column: Option<&Hitbox>,
    window: &mut Window,
    cx: &mut Context<EditorView>,
) {
    if view.pointer_on_popover(position) {
        view.hover_at(None, modifiers, window, cx);
        view.keep_popover();
        return;
    }
    let over = text.is_hovered_at(position, window).then_some(position);
    let over_column = column
        .filter(|column| column.is_hovered_at(position, window))
        .map(|_| position);
    view.hover_at(over, modifiers, window, cx);
    // An annotation's popover, or else the text's.
    if !view.hover_annotation(over_column, window, cx) {
        view.hover_diagnostics(over, window, cx);
    }
}

/// [`pointer_moved`] for the still pointer, if it's in the window, over the
/// last frame: once the popover it left has hidden, what's under it starts
/// its own wait.
pub(crate) fn pointer_still(
    view: &mut EditorView,
    window: &mut Window,
    cx: &mut Context<EditorView>,
) {
    let id = window.window_handle().window_id();
    let outside = cx
        .try_global::<PointerOutside>()
        .is_some_and(|outside| outside.0.contains(&id));
    let Some(layout) = view.layout.as_ref().filter(|_| !outside) else {
        return;
    };
    let (text, column) = (layout.text.clone(), layout.annotation_hitbox.clone());
    let (position, modifiers) = (window.mouse_position(), window.modifiers());
    pointer_moved(
        view,
        position,
        &modifiers,
        &text,
        column.as_ref(),
        window,
        cx,
    );
}

/// The display column the character at `offset`, which `row` shows, starts
/// at: past any hint or inlay inserted before it.
fn start_column(row: &layout::RowLayout<Line>, offset: usize) -> usize {
    let column = row
        .expanded
        .to_display_after_hints(offset - row.shown().start);
    match row.expanded.inlay_range() {
        Some(inlay) if inlay.start == column => inlay.end,
        _ => column,
    }
}

/// Where what's drawn under or behind the text from `offset` starts on `row`:
/// [`layout::RowLayout::x_for_offset`], which is before anything inserted there, or
/// past it, at the character's [`start_column`].
fn start_x(
    row: &layout::RowLayout<Line>,
    offset: usize,
    long_rows: &mut LongRows,
    glyph_widths: &mut GlyphWidths,
) -> f64 {
    let shown = row.shown();
    if shown.contains(&offset) {
        let column = start_column(row, offset);
        if column != row.expanded.to_display(offset - shown.start) {
            return row.start_x() + f64::from(row.line.x_for_index(column));
        }
    }
    row.x_for_offset(offset, long_rows, glyph_widths)
}

/// A 1 px underline under each piece of `range` on the frame's rows, just
/// below the baseline, in the colour of the text it starts under, else
/// `color`.
fn underlines(
    layout: &mut FrameLayout,
    range: &Range<usize>,
    color: Hsla,
) -> Vec<(Bounds<Pixels>, Hsla)> {
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let mut pieces = Vec::new();
    for row in &frame.rows {
        let (start, end) = (range.start.max(row.start), range.end.min(row.end));
        if start >= end {
            continue;
        }
        let left = frame.view_x(start_x(row, start, long_rows, glyph_widths));
        let right = frame.view_x(row.x_for_offset(end, long_rows, glyph_widths));
        let line = &row.line.layout;
        let (ascent, descent): (f32, f32) = (line.ascent.into(), line.descent.into());
        let baseline =
            frame.row_top(row.row) + (frame.line_height - ascent - descent) / 2. + ascent;
        let shown = row.shown();
        let color = (shown.start..shown.end)
            .contains(&start)
            .then(|| row.line.color_at(start_column(row, start)))
            .flatten()
            .unwrap_or(color);
        let rect = Rect {
            x: left,
            y: baseline.round() + 1.,
            width: right - left,
            height: 1.,
        };
        pieces.push((rect, color));
    }
    pieces
        .into_iter()
        .map(|(rect, color)| (layout.bounds(rect), color))
        .collect()
}

/// How thick a diagnostic's wavy underline is; its wave is three times
/// as tall.
const SQUIGGLE: f32 = 1.;

/// A squiggle: where it starts and how wide it is, in window coordinates,
/// its height the stroke's thickness, and its style.
type Squiggle = (Bounds<Pixels>, UnderlineStyle);

/// A gutter mark: the buffer row, its box in window coordinates, and its
/// colour.
type Mark = (u32, Bounds<Pixels>, Hsla);

/// A problem dot's diameter, of the problem column's width.
const PROBLEM_DOT: f32 = 0.6;

/// For `diagnostics`, in the frame's text: a wavy underline under each
/// piece of each one on the frame's rows, in its severity's colour, the most
/// severe last, so on top; and, in the gutter's problem column
/// ([`Frame::problem_column`], right of the line numbers), a dot on the first
/// display row of each buffer row one covers, in the colour of the most
/// severe covering it. An empty range is underlined under the char after
/// it, or a space's width at a row's end.
fn diagnostic_marks(
    layout: &mut FrameLayout,
    text: &Text,
    diagnostics: &[fe_editor::diagnostics::DiagnosticEntry<'_>],
    theme: &EditorTheme,
) -> (Vec<Squiggle>, Vec<Mark>) {
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let (Some(first), Some(last)) = (frame.rows.first(), frame.rows.last()) else {
        return (Vec::new(), Vec::new());
    };
    let shown = first.start..last.end;
    let mut pieces = Vec::new();
    let mut rows: HashMap<u32, fe_editor::diagnostics::Severity> = HashMap::new();
    for entry in diagnostics {
        let range = entry.range.clone();
        if range.start > shown.end || range.end < shown.start {
            continue;
        }
        // Every shown buffer row it covers: through the row its end is
        // on, unless that end is the row's start.
        let first_row = text.offset_to_point(range.start).row;
        let mut last_row = text.offset_to_point(range.end).row;
        if last_row > first_row && range.end == text.row_start(last_row) {
            last_row -= 1;
        }
        let covered = first_row.max(first.buffer_row)..=last_row.min(last.buffer_row);
        for row in covered {
            let worst = rows.entry(row).or_insert(entry.severity);
            *worst = (*worst).max(entry.severity);
        }
        let end = match range.is_empty() {
            true => text.clip_offset(range.end + 1, fe_buffer::Bias::Right),
            false => range.end,
        };
        for row in &frame.rows {
            let (start, end) = (range.start.max(row.start), end.min(row.end));
            // An empty one only on the row its caret would be on, not
            // also at the start of the next.
            let on_row = match range.is_empty() {
                true => row.contains(range.start),
                false => start < end && row.contains(start),
            };
            if !on_row {
                continue;
            }
            let left = frame.view_x(start_x(row, start, long_rows, glyph_widths));
            let right = match start < end {
                true => frame.view_x(row.x_for_offset(end, long_rows, glyph_widths)),
                false => left + glyph_widths.char_width(' '),
            };
            let line = &row.line.layout;
            let (ascent, descent): (f32, f32) = (line.ascent.into(), line.descent.into());
            let baseline =
                frame.row_top(row.row) + (frame.line_height - ascent - descent) / 2. + ascent;
            let rect = Rect {
                x: left,
                y: baseline.round() + 1.,
                width: right - left,
                height: SQUIGGLE,
            };
            // Faded instead, for a hint.
            if !(entry.severity == Severity::Hint && is_unnecessary(entry)) {
                pieces.push((entry.severity, rect));
            }
        }
    }
    pieces.sort_by_key(|(severity, _)| *severity);
    // Centred in the problem column, whatever the line height.
    let column = frame.problem_column;
    let side = (column.width * PROBLEM_DOT).round().min(frame.line_height);
    let marks: Vec<(u32, Rect, Hsla)> = (frame.rows.iter())
        .filter(|row| row.start == text.row_start(row.buffer_row))
        .filter_map(|row| {
            let severity = rows.get(&row.buffer_row)?;
            let rect = Rect {
                x: column.x + (column.width - side) / 2.,
                y: frame.row_top(row.row) + (frame.line_height - side) / 2.,
                width: side,
                height: side,
            };
            Some((row.buffer_row, rect, theme.diagnostic_color(*severity)))
        })
        .collect();
    let squiggles = (pieces.into_iter())
        .map(|(severity, rect)| {
            let style = UnderlineStyle {
                thickness: px(rect.height),
                color: Some(theme.diagnostic_color(severity)),
                wavy: true,
            };
            (layout.bounds(rect), style)
        })
        .collect();
    let marks = (marks.into_iter())
        .map(|(row, rect, color)| (row, layout.bounds(rect), color))
        .collect();
    (squiggles, marks)
}

/// The lines through the frame's struck text, a box each in window
/// coordinates: a run of struck glyphs on a row, whatever struck it, as
/// GPUI draws them with the row's text. For tests of what's struck once.
fn struck_boxes(layout: &FrameLayout) -> Vec<Bounds<Pixels>> {
    let frame = &layout.frame;
    let mut boxes = Vec::new();
    for row in &frame.rows {
        let line = &row.line;
        let (ascent, descent): (f32, f32) = (line.layout.ascent.into(), line.layout.descent.into());
        let baseline =
            frame.row_top(row.row) + (frame.line_height - ascent - descent) / 2. + ascent;
        let mut end = 0;
        let mut open: Option<usize> = None;
        for run in line.decorations.iter().chain([&DecorationRun {
            len: 0,
            color: Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }]) {
            match (open, run.strikethrough.is_some() && run.len > 0) {
                (None, true) => open = Some(end),
                (Some(start), false) => {
                    let (left, right) = (line.x_for_index(start), line.x_for_index(end));
                    boxes.push(layout.bounds(Rect {
                        x: frame.view_x(row.start_x() + f64::from(left)),
                        y: baseline - ascent / 2.,
                        width: right - left,
                        height: STRIKETHROUGH_THICKNESS,
                    }));
                    open = None;
                }
                _ => {}
            }
            end += run.len as usize;
        }
    }
    boxes
}

/// How much of its alpha text covered by an Unnecessary diagnostic keeps,
/// as in VS Code's `editorUnnecessaryCode.opacity`.
const UNNECESSARY_OPACITY: f32 = 0.67;

fn is_unnecessary(entry: &fe_editor::diagnostics::DiagnosticEntry<'_>) -> bool {
    entry.tags.contains(&DiagnosticTag::Unnecessary)
}

/// The ranges Deprecated diagnostics cover, sorted and merged.
pub(crate) fn deprecated_ranges(
    diagnostics: &[fe_editor::diagnostics::DiagnosticEntry<'_>],
) -> Vec<Range<usize>> {
    let ranges = (diagnostics.iter())
        .filter(|entry| entry.tags.contains(&DiagnosticTag::Deprecated))
        .map(|entry| entry.range.clone())
        .collect();
    merged_ranges(ranges, &[])
}

/// `ranges` and `more`, without the empty ones, sorted and merged where
/// they overlap or touch.
pub(super) fn merged_ranges(
    mut ranges: Vec<Range<usize>>,
    more: &[Range<usize>],
) -> Vec<Range<usize>> {
    ranges.extend(more.iter().cloned());
    ranges.retain(|range| !range.is_empty());
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// The ranges Unnecessary diagnostics cover, sorted and merged so
/// overlapping ones fade once.
pub(crate) fn unnecessary_ranges(
    diagnostics: &[fe_editor::diagnostics::DiagnosticEntry<'_>],
) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = (diagnostics.iter())
        .filter(|entry| is_unnecessary(entry) && !entry.range.is_empty())
        .map(|entry| entry.range.clone())
        .collect();
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// `spans` with the parts inside `fade` (sorted, merged) at
/// [`UNNECESSARY_OPACITY`] of their alpha, and the parts of `fade` within
/// `range` that they leave uncovered added in `text`, faded.
fn fade_spans<S: HighlightStyle>(
    spans: Vec<StyledSpan<S>>,
    fade: &[Range<usize>],
    range: &Range<usize>,
    text: S,
) -> Vec<StyledSpan<S>> {
    let faded = |style: S| {
        let color = style.color();
        style.with_color(Hsla {
            a: color.a * UNNECESSARY_OPACITY,
            ..color
        })
    };
    restyle_spans(spans, fade, range, text, faded)
}

/// `spans` with the parts inside `struck` (sorted, merged) struck through,
/// and the parts of `struck` within `range` that they leave uncovered added
/// in `text`, struck: a `Strikethrough` decoration's text keeps its colour
/// and face.
pub(super) fn strike_spans<S: HighlightStyle>(
    spans: Vec<StyledSpan<S>>,
    struck: &[Range<usize>],
    range: &Range<usize>,
    text: S,
) -> Vec<StyledSpan<S>> {
    if struck.is_empty() {
        return spans;
    }
    restyle_spans(spans, struck, range, text, S::struck)
}

/// `spans` with the parts inside `inside` (sorted, merged) in the style
/// `restyle` gives theirs, and the parts of `inside` within `range` that
/// they leave uncovered added in `restyle(text)`.
fn restyle_spans<S: HighlightStyle>(
    spans: Vec<StyledSpan<S>>,
    inside: &[Range<usize>],
    range: &Range<usize>,
    text: S,
    restyle: impl Fn(S) -> S,
) -> Vec<StyledSpan<S>> {
    let (fade, faded) = (inside, restyle);
    let mut out = Vec::new();
    let mut covered = Vec::new();
    for span in spans {
        let mut at = span.range.start;
        for inside in fade {
            let (start, end) = (inside.start.max(at), inside.end.min(span.range.end));
            if start >= end {
                continue;
            }
            if at < start {
                out.push(StyledSpan {
                    range: at..start,
                    style: span.style,
                });
            }
            out.push(StyledSpan {
                range: start..end,
                style: faded(span.style),
            });
            at = end;
        }
        if at < span.range.end {
            out.push(StyledSpan {
                range: at..span.range.end,
                style: span.style,
            });
        }
        covered.push(span.range);
    }
    // What of the faded ranges no span covers.
    covered.sort_by_key(|range| range.start);
    for inside in fade {
        let mut at = inside.start.max(range.start);
        let end = inside.end.min(range.end);
        for span in &covered {
            if span.end <= at || span.start >= end {
                continue;
            }
            if at < span.start {
                out.push(StyledSpan {
                    range: at..span.start,
                    style: faded(text),
                });
            }
            at = at.max(span.end);
        }
        if at < end {
            out.push(StyledSpan {
                range: at..end,
                style: faded(text),
            });
        }
    }
    out.sort_by_key(|span| span.range.start);
    out
}

/// The code size the design's gutter widths are given at
/// (`docs/design/design-system.md#editor`): 97 px in all at 13 px.
const GUTTER_DESIGN_SIZE: f32 = 13.;
/// The breakpoint lane, left of the line numbers, always reserved: the
/// debugger's glyphs centre in it ([`crate::view::breakpoints::lane_slot`]).
pub(crate) const GUTTER_LANE: f32 = 16.;
/// How wide the row's ground outlines a frame arrow drawn over a
/// breakpoint, cutting it out of the dot.
const GUTTER_ARROW_CUT: f32 = 1.;
/// The room between the breakpoint lane and the line numbers.
const GUTTER_INSET: f32 = 4.;
/// The line numbers, right-aligned.
const GUTTER_NUMBERS: f32 = 38.;
/// The problem dot's column, right of the numbers.
const GUTTER_DOT: f32 = 10.;
/// The fold column, reserved whether or not a chevron shows.
const GUTTER_FOLD: f32 = 16.;
/// The change bar, at the change lane's left edge.
const GUTTER_BAR: f32 = 3.;
/// Clear room between the change bar and the code.
const GUTTER_GAP: f32 = 10.;
/// A test-coverage strip, in the change lane's gap.
const GUTTER_COVERAGE: f32 = 2.;
/// A chevron's hover tile, centred in the fold column.
const GUTTER_CHEVRON: f32 = 14.;
/// The room left of a line number whose digits outgrow [`GUTTER_NUMBERS`].
const GUTTER_NUMBERS_PAD: f32 = 8.;

/// The gutter's columns for code `font_size` px: the design's widths at
/// [`GUTTER_DESIGN_SIZE`], scaled with the font and rounded to whole pixels.
/// Left to right: the breakpoint lane ([`GUTTER_LANE`]), the line numbers
/// ([`GUTTER_INSET`] and [`GUTTER_NUMBERS`]), the problem dot, the fold column, and the change
/// lane (the bar and the gap to the code). The numbers hold `digits` digits
/// at least ([`layout::Gutter::digits`]).
pub(crate) fn gutter_columns(font_size: f32, digits: u32) -> layout::Gutter {
    let scaled = |width: f32| (width * font_size / GUTTER_DESIGN_SIZE).round();
    layout::Gutter {
        breakpoint_lane: scaled(GUTTER_LANE),
        numbers: scaled(GUTTER_INSET + GUTTER_NUMBERS),
        numbers_pad: scaled(GUTTER_NUMBERS_PAD),
        number_gap: scaled(GUTTER_DOT),
        fold_column: scaled(GUTTER_FOLD),
        change_lane: scaled(GUTTER_BAR + GUTTER_GAP),
        chevron: scaled(GUTTER_CHEVRON),
        digits,
    }
}

/// The fold toggle under the pointer in the gutter.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HoveredFold {
    /// The buffer row it heads.
    pub(crate) row: u32,
    /// An open fold's candidate, header first, and the row its closing
    /// up-chevron shows on: the syntax node's last row
    /// ([`fe_syntax::fold_candidate_closing`]), or a server range's last;
    /// none for a folded row's.
    pub(crate) open: Option<(RangeInclusive<u32>, u32)>,
}

/// The fold toggle under the pointer in `frame`, laid out at `origin`, while
/// `view`'s gutter is hovered: its row and, unless it's folded, its
/// candidate from the server's ranges or else the syntax tree's.
fn hovered_fold(
    frame: &Frame<Line>,
    origin: Point<Pixels>,
    view: &EditorView,
    syntax: Option<&Syntax>,
    server_folds: Option<&[RangeInclusive<u32>]>,
    window: &Window,
) -> Option<HoveredFold> {
    if !view.fold_column_hovered {
        return None;
    }
    let row = toggle_under(frame, origin, window.mouse_position())?;
    let toggle = frame
        .fold_toggles
        .iter()
        .find(|toggle| toggle.buffer_row == row)?;
    // A server's range says nothing of a closer: its closing row is the last
    // one it folds away. A syntax candidate's is its node's last row, the
    // `}`, `end` or `*/` row a candidate stops before.
    let open = match (toggle.folded, server_folds) {
        (true, _) => None,
        (false, Some(ranges)) => crate::server_folds::range_at(ranges, row)
            .filter(|range| *range.start() == row)
            .map(|range| {
                let closing = *range.end();
                (range, closing)
            }),
        (false, None) => syntax.and_then(|syntax| fe_syntax::fold_candidate_closing(syntax, row)),
    };
    Some(HoveredFold { row, open })
}

/// The buffer row of the fold toggle of `frame` (laid out at `origin`) under
/// window `position`.
fn toggle_under(
    frame: &Frame<Line>,
    origin: Point<Pixels>,
    position: Point<Pixels>,
) -> Option<u32> {
    let at = Vec2 {
        x: (position.x - origin.x).into(),
        y: (position.y - origin.y).into(),
    };
    (frame.fold_toggles.iter())
        .find(|toggle| toggle.rect.contains(at))
        .map(|toggle| toggle.buffer_row)
}

/// What a frame drew in its gutter, in window coordinates: for tests
/// outside the crate ([`EditorView::drawn_gutter`]).
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawnGutter {
    /// The breakpoint lane, left of [`DrawnGutter::columns`].
    pub lane: Bounds<Pixels>,
    /// Left to right after the lane: the room before the line numbers, the
    /// numbers, the problem dot's column, the fold column, the change bar
    /// and the gap to the code.
    pub columns: [Bounds<Pixels>; 6],
    /// The x the code starts at, before any scrolling.
    pub text_left: Pixels,
    pub chevrons: Vec<DrawnChevron>,
    /// The problem dots: each one's buffer row, bounds and colour.
    pub dots: Vec<(u32, Bounds<Pixels>, Hsla)>,
    /// The agent lane's dots, and their colour.
    pub agent_dots: Vec<Bounds<Pixels>>,
    pub agent_dot_color: Hsla,
    /// The change bars, after the agent lane took its rows from them.
    pub bars: Vec<(Bounds<Pixels>, Hsla)>,
    /// The notches marking removed lines.
    pub notches: Vec<(Bounds<Pixels>, Hsla)>,
    /// The test-coverage marks, in the change lane's gap right of the bars,
    /// top to bottom: one strip for each display row covered or uncovered,
    /// two dashes, one above the other, for each partly covered one.
    pub coverage: Vec<(Bounds<Pixels>, CoverageMark, Hsla)>,
    /// The indent guides, and whether each is a step brighter.
    pub indent_guides: Vec<(Bounds<Pixels>, bool)>,
    /// The debugger's glyphs in the lane ([`EditorView::set_breakpoints`]),
    /// each row's breakpoint before its frame arrow.
    pub breakpoints: Vec<DrawnBreakpoint>,
    /// The host's glyphs in the lane ([`EditorView::set_lane_glyphs`]), by
    /// row.
    pub lane_glyphs: Vec<DrawnLaneGlyph>,
    /// The buffer rows whose line numbers were drawn.
    pub numbers: Vec<u32>,
    /// The hover tile behind the line number under the pointer, with the
    /// debugger's handlers: its buffer row, bounds and colour.
    pub number_tile: Option<(u32, Bounds<Pixels>, Hsla)>,
    /// The debugger's bands' edges at the code's left, and their colours.
    pub band_edges: Vec<(Bounds<Pixels>, Hsla)>,
    /// The host's glyph ([`EditorView::set_gutter_glyph`]): its buffer row
    /// and bounds.
    pub glyph: Option<(u32, Bounds<Pixels>)>,
}

/// A debugger's glyph drawn in the breakpoint lane.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnBreakpoint {
    /// The buffer row it's on.
    pub row: u32,
    pub glyph: BreakpointGlyph,
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
    /// A frame arrow over its row's breakpoint: the row's ground, which
    /// outlines the arrow [`GUTTER_ARROW_CUT`] wide, cut out of the dot.
    pub cut: Option<Hsla>,
}

/// A host's glyph drawn in the breakpoint lane.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnLaneGlyph {
    /// The buffer row it's on.
    pub row: u32,
    pub kind: crate::LaneGlyphKind,
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
}

/// Which glyph: a breakpoint's state's or a frame arrow.
#[doc(hidden)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BreakpointGlyph {
    /// An enabled breakpoint: a filled dot.
    Dot,
    /// An unverified one: a ring.
    Ring,
    /// A disabled one: a grey dot.
    Disabled,
    /// The current frame: a filled arrow.
    CurrentArrow,
    /// A caller frame: an outlined arrow.
    CallerArrow,
}

/// A chevron drawn in the fold column.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnChevron {
    /// The buffer row it's on.
    pub row: u32,
    pub kind: ChevronKind,
    /// Drawn at full strength on the hover tile.
    pub hovered: bool,
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
}

/// Which way a chevron points.
#[doc(hidden)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ChevronKind {
    /// Down: an open fold's header.
    Open,
    /// Right: a folded row.
    Folded,
    /// Up, and smaller: the hovered fold's closing row.
    Closing,
}

impl EditorView {
    /// What the last frame drew in the gutter: `None` before the first. For
    /// tests outside the crate.
    #[doc(hidden)]
    pub fn drawn_gutter(&self) -> Option<&DrawnGutter> {
        Some(&self.layout.as_ref()?.drawn_gutter)
    }

    /// What the last frame drew of the language-server annotations and the
    /// search matches: `None` before the first. For tests outside the crate.
    #[doc(hidden)]
    pub fn drawn_annotations(&self) -> Option<&DrawnAnnotations> {
        Some(&self.layout.as_ref()?.drawn_annotations)
    }
}

/// What a frame drew of the language-server annotations and the search
/// matches, in window coordinates: for tests outside the crate
/// ([`EditorView::drawn_annotations`]).
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawnAnnotations {
    /// The inlay hints' pills.
    pub inlay_hints: Vec<DrawnPill>,
    /// The diagnostics' messages after their rows: each one's buffer row,
    /// bounds and colour.
    pub inline_diagnostics: Vec<(u32, Bounds<Pixels>, Hsla)>,
    /// The decorations' highlights, the identifier's uses among them.
    pub highlights: Vec<(Bounds<Pixels>, Hsla)>,
    /// The diagnostics' squiggles and the decorations' underlines, a
    /// mutable binding's among them: each one's bounds, as tall as it's
    /// thick, colour and whether it's wavy.
    pub underlines: Vec<(Bounds<Pixels>, Hsla, bool)>,
    /// The search matches but the current one.
    pub matches: Vec<(Bounds<Pixels>, Hsla)>,
    /// The current search match, a rect for each row it's on.
    pub current_match: Vec<(Bounds<Pixels>, Hsla)>,
    /// The lens rows' text, items and separators, in order.
    pub lenses: Vec<DrawnText>,
}

/// A piece of text a frame drew.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnText {
    pub text: SharedString,
    pub font: Font,
    pub font_size: Pixels,
    pub color: Hsla,
    /// Where it's drawn: from its origin, as wide as it's shaped.
    pub bounds: Bounds<Pixels>,
}

/// An inlay hint's pill.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnPill {
    pub bounds: Bounds<Pixels>,
    pub background: Hsla,
    pub corner_radius: Pixels,
    pub text: DrawnText,
}

/// The agent lane's runs: those of the annotations' agent rows and of the
/// dotted decorations, joined where they meet or overlap, so a row in both
/// gets its dots once.
fn agent_lane_runs(annotated: Vec<(f32, f32)>, dotted: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut runs = annotated;
    runs.extend(dotted);
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<(f32, f32)> = Vec::with_capacity(runs.len());
    for (top, bottom) in runs {
        match joined.last_mut() {
            Some(last) if top <= last.1 => last.1 = last.1.max(bottom),
            _ => joined.push((top, bottom)),
        }
    }
    joined
}

/// Takes the agent lane's rows out of the change bars: an agent's rows show
/// its lane instead.
fn clear_bars_from_agent_runs(layout: &mut FrameLayout) {
    if layout.agent_runs.is_empty() {
        return;
    }
    let runs: Vec<(Pixels, Pixels)> = (layout.agent_runs.iter())
        .map(|&(top, bottom)| {
            let bounds = layout.bounds(Rect {
                x: 0.,
                y: top,
                width: 0.,
                height: bottom - top,
            });
            (bounds.top(), bounds.bottom())
        })
        .collect();
    let placed = mem::take(&mut layout.decorations.placed);
    for placed in placed {
        if placed.kind != DecorationKind::Gutter(fe_editor::decorations::GutterMark::Bar) {
            layout.decorations.placed.push(placed);
            continue;
        }
        // What's left of the bar between the runs over it.
        let (mut top, bottom) = (placed.bounds.top(), placed.bounds.bottom());
        for &(run_top, run_bottom) in &runs {
            if run_bottom <= top || run_top >= bottom {
                continue;
            }
            if run_top > top {
                layout
                    .decorations
                    .placed
                    .push(bar_piece(&placed, top, run_top));
            }
            top = top.max(run_bottom);
        }
        if top < bottom {
            layout
                .decorations
                .placed
                .push(bar_piece(&placed, top, bottom));
        }
    }
}

/// `bar` from `top` to `bottom`, its ends still rounded.
fn bar_piece(bar: &decorations::Placed, top: Pixels, bottom: Pixels) -> decorations::Placed {
    let mut piece = bar.clone();
    piece.bounds = Bounds::from_corners(
        point(bar.bounds.left(), top),
        point(bar.bounds.right(), bottom),
    );
    piece.corner_radius = piece.corner_radius.min((bottom - top) / 2.);
    piece
}

/// The agent lane's dots: circles a change bar wide at the bar's left
/// edge, one every two bar widths down each run, placed by the document's
/// y so they keep their places as it scrolls.
fn agent_lane_dots(layout: &FrameLayout, window: &Window) -> Vec<Bounds<Pixels>> {
    let frame = &layout.frame;
    let lane = frame.change_lane;
    let scale = window.scale_factor();
    let side = (change_bar_width(lane.width) * scale).round().max(1.) / scale;
    let period = side * 2.;
    let mut dots = Vec::new();
    for &(top, bottom) in &layout.agent_runs {
        let mut y = ((top + frame.scroll.y) / period).ceil() * period - frame.scroll.y;
        while y + side <= bottom {
            dots.push(layout.bounds(Rect {
                x: lane.x,
                y,
                width: side,
                height: side,
            }));
            y += period;
        }
    }
    dots
}

/// The agent lane's colour: [`Tint::Agent`](fe_editor::decorations::Tint::Agent)'s.
fn agent_lane_color(theme: &EditorTheme) -> Hsla {
    decorations::tint_color(theme, fe_editor::decorations::Tint::Agent)
}

/// Paints the agent lane's `dots` in `color`.
fn paint_agent_lane(dots: &[Bounds<Pixels>], color: Hsla, window: &mut Window) {
    for &dot in dots {
        window.paint_quad(fill(dot, color).corner_radii(dot.size.width / 2.));
    }
}

/// What `layout` drew in the gutter, with the problem dots `marks`, the agent
/// lane's dots and the chevrons as they were painted.
fn drawn_gutter(
    layout: &FrameLayout,
    theme: &EditorTheme,
    marks: &[Mark],
    agent_dots: Vec<Bounds<Pixels>>,
    chevrons: Vec<DrawnChevron>,
) -> DrawnGutter {
    use fe_editor::decorations::GutterMark;
    let frame = &layout.frame;
    let lane = frame.breakpoint_lane;
    let left = lane.x + lane.width;
    let inset = (GUTTER_INSET * f32::from(theme.font_size) / GUTTER_DESIGN_SIZE).round();
    let (problem, fold, change) = (frame.problem_column, frame.fold_column, frame.change_lane);
    let bar = change_bar_width(change.width);
    let span = |from: f32, to: f32| {
        layout.bounds(Rect {
            x: from,
            y: 0.,
            width: (to - from).max(0.),
            height: frame.height,
        })
    };
    let marks_of = |mark: GutterMark| {
        (layout.decorations.placed.iter())
            .filter(|placed| placed.kind == DecorationKind::Gutter(mark))
            .map(|placed| (placed.bounds, placed.color))
            .collect()
    };
    DrawnGutter {
        lane: span(lane.x, left),
        columns: [
            span(left, left + inset),
            span(left + inset, problem.x),
            span(problem.x, problem.x + problem.width),
            span(fold.x, fold.x + fold.width),
            span(change.x, change.x + bar),
            span(change.x + bar, frame.text_left),
        ],
        text_left: layout.origin.x + px(frame.text_left),
        chevrons,
        dots: marks.to_vec(),
        agent_dots,
        agent_dot_color: agent_lane_color(theme),
        bars: marks_of(GutterMark::Bar),
        notches: marks_of(GutterMark::Deletion),
        coverage: (layout.decorations.placed.iter())
            .filter_map(|placed| match placed.kind {
                DecorationKind::Gutter(GutterMark::Coverage(mark)) => {
                    Some((placed.bounds, mark, placed.color))
                }
                _ => None,
            })
            .collect(),
        indent_guides: (layout.indent_guides.iter())
            .map(|guide| (guide.bounds, guide.color == theme.indent_guide_active))
            .collect(),
        ..DrawnGutter::default()
    }
}

/// How wide a test-coverage strip is in a change lane `lane` wide, before
/// it's rounded to device pixels: the design's [`GUTTER_COVERAGE`] of the
/// lane's [`GUTTER_BAR`] and [`GUTTER_GAP`], so it scales with the font as
/// the bar does.
pub(crate) fn coverage_strip_width(lane: f32) -> f32 {
    lane * GUTTER_COVERAGE / (GUTTER_BAR + GUTTER_GAP)
}

/// How wide a change bar is in a change lane `lane` wide: the design's
/// [`GUTTER_BAR`] of [`GUTTER_BAR`] and [`GUTTER_GAP`].
pub(crate) fn change_bar_width(lane: f32) -> f32 {
    lane * GUTTER_BAR / (GUTTER_BAR + GUTTER_GAP)
}

/// Sets whether the pointer is over the gutter, `column`, in the rendered
/// frame, and over which fold toggle. Unlike
/// [`Hitbox::is_hovered`], this holds after a key press too (GPUI's
/// keyboard modality suppresses hover, but a key doesn't move the pointer),
/// while still honouring clipping and whatever covers the column.
fn reconcile_fold_column(
    view: &WeakEntity<EditorView>,
    column: &Hitbox,
    window: &Window,
    cx: &mut App,
) {
    let id = window.window_handle().window_id();
    let outside = cx
        .try_global::<PointerOutside>()
        .is_some_and(|outside| outside.0.contains(&id));
    let seen = (cx.try_global::<PointerSeen>()).is_some_and(|seen| seen.0.contains(&id));
    let position = window.mouse_position();
    let hovered = seen && !outside && column.is_hovered_at(position, window);
    set_gutter_hovered(view, hovered.then_some(position), cx);
}

/// Sets whether the pointer is over the gutter, at `position` if it is, and
/// draws again when that changes or it moves onto another fold toggle, or
/// another line number's hover tile, than the last frame drew hovered.
fn set_gutter_hovered(
    view: &WeakEntity<EditorView>,
    position: Option<Point<Pixels>>,
    cx: &mut App,
) {
    view.update(cx, |view, cx| {
        let hovered = position.is_some();
        let layout = view.layout.as_ref();
        let toggle = position
            .zip(layout)
            .and_then(|(position, layout)| toggle_under(&layout.frame, layout.origin, position));
        let drawn = layout.and_then(|layout| layout.hovered_fold.as_ref().map(|fold| fold.row));
        // With the debugger's handlers, the line number's hover tile
        // follows the pointer from row to row.
        let tile = position.and_then(|position| view.breakpoint_row_at(position));
        let drawn_tile = layout.and_then(|layout| layout.drawn_gutter.number_tile.map(|t| t.0));
        if view.fold_column_hovered != hovered
            || (hovered && toggle != drawn)
            || (hovered && tile != drawn_tile)
        {
            view.fold_column_hovered = hovered;
            cx.notify();
        }
    })
    .ok();
}

/// The three points of a chevron stroked in `chevron`: pointing down for a
/// fold that's open, right for a folded one. It spans 60% of the box across
/// and 30% along.
pub(crate) fn chevron_points(chevron: Bounds<Pixels>, folded: bool) -> [Point<Pixels>; 3] {
    let side = chevron.size.width;
    let centre = chevron.center();
    let (across, along) = (side * 0.3, side * 0.15);
    let at = |x: Pixels, y: Pixels| centre + point(x, y);
    if folded {
        [at(-along, -across), at(along, px(0.)), at(-along, across)]
    } else {
        [at(-across, -along), at(px(0.), along), at(across, -along)]
    }
}

/// The three points of an up-chevron stroked in `chevron`, as
/// [`chevron_points`]' open one turned over.
fn up_chevron_points(chevron: Bounds<Pixels>) -> [Point<Pixels>; 3] {
    let [start, tip, end] = chevron_points(chevron, false);
    let centre = chevron.center();
    let flip = |at: Point<Pixels>| point(at.x, centre.y * 2. - at.y);
    [flip(start), flip(tip), flip(end)]
}

/// The breakpoint lane's and line numbers' click targets, with the
/// debugger's handlers:
/// each shown buffer row's, over all its display rows, in window
/// coordinates, and its mark.
fn breakpoint_targets(
    layout: &FrameLayout,
    view: &EditorView,
) -> Vec<(u32, Bounds<Pixels>, Option<crate::BreakpointMark>)> {
    if !view.gutter || !view.has_breakpoint_handlers() {
        return Vec::new();
    }
    let marks = view.breakpoint_marks();
    let frame = &layout.frame;
    let column = crate::view::breakpoints::number_column(layout);
    let mut out: Vec<(u32, Bounds<Pixels>, Option<crate::BreakpointMark>)> = Vec::new();
    for row in &frame.rows {
        let bounds = layout.bounds(Rect {
            x: column.x,
            y: frame.row_top(row.row),
            width: column.width,
            height: frame.line_height,
        });
        match out.last_mut() {
            Some((last, shown, _)) if *last == row.buffer_row => *shown = shown.union(&bounds),
            _ => {
                let mark = (marks.binary_search_by_key(&row.buffer_row, |mark| mark.row))
                    .ok()
                    .map(|at| marks[at].clone());
                out.push((row.buffer_row, bounds, mark));
            }
        }
    }
    out
}

/// The number hover tile's corner radius, of its height: the design's 4 px
/// of 16.
const NUMBER_TILE_RADIUS: f32 = 4. / 16.;

/// The buffer row whose line number sits at frame `y`: the row starting a
/// buffer row there.
fn number_row(frame: &Frame<Line>, text: &Text, y: f32) -> Option<u32> {
    (frame.rows.iter())
        .find(|row| frame.row_top(row.row) == y && row.start == text.row_start(row.buffer_row))
        .map(|row| row.buffer_row)
}

/// The debugger's glyphs to draw in the breakpoint lane, in window
/// coordinates: on each shown buffer row's first display row, the
/// breakpoint's centred in the lane and then the frame arrow, centred too,
/// over it, cut out of it by the row's ground. None without a gutter.
/// `tile_row` is the row the number hover tile is on, if any.
fn breakpoint_glyphs(
    layout: &FrameLayout,
    view: &EditorView,
    tile_row: Option<u32>,
) -> Vec<DrawnBreakpoint> {
    use crate::view::breakpoints::{BreakpointState, FrameArrow, breakpoint_slot, frame_slot};
    if !view.gutter {
        return Vec::new();
    }
    let marks = view.breakpoint_marks();
    if marks.is_empty() {
        return Vec::new();
    }
    let frame = &layout.frame;
    let text = view.model.text();
    let theme = &view.theme;
    let font_size = f32::from(theme.font_size);
    let lane = frame.breakpoint_lane;
    let mut drawn = Vec::new();
    for row in &frame.rows {
        if row.start != text.row_start(row.buffer_row) {
            continue;
        }
        let Ok(at) = marks.binary_search_by_key(&row.buffer_row, |mark| mark.row) else {
            continue;
        };
        let mark = &marks[at];
        let top = frame.row_top(row.row);
        // What the lane is painted with on this row: the editor, the
        // cursor line over it, a proposal's band of old rows across the
        // gutter over that ([`proposal::paint_bands`], in the theme's
        // `diff_removed_row`), and the hover tile over those.
        let mut ground = theme.background;
        let on_row = |band: &Rect| band.y <= top && top < band.y + band.height;
        if frame.active_lines.iter().any(on_row) && view.paints_cursor_line() {
            ground = ground.blend(theme.active_line);
        }
        if layout.proposals.removed.iter().any(on_row) {
            ground = ground.blend(theme.diff_removed_row);
        }
        if tile_row == Some(row.buffer_row) {
            ground = ground.blend(theme.fold_hover);
        }
        if let Some(state) = &mark.breakpoint {
            let (glyph, color) = match state {
                BreakpointState::Enabled => (BreakpointGlyph::Dot, theme.debug_breakpoint),
                BreakpointState::Unverified { .. } => {
                    (BreakpointGlyph::Ring, theme.debug_breakpoint)
                }
                BreakpointState::Disabled => {
                    (BreakpointGlyph::Disabled, theme.debug_breakpoint_disabled)
                }
            };
            let slot = breakpoint_slot(lane, top, frame.line_height, font_size);
            drawn.push(DrawnBreakpoint {
                row: row.buffer_row,
                glyph,
                bounds: layout.bounds(slot),
                color,
                cut: None,
            });
        }
        if let Some(arrow) = mark.frame {
            let glyph = match arrow {
                FrameArrow::Current => BreakpointGlyph::CurrentArrow,
                FrameArrow::Caller => BreakpointGlyph::CallerArrow,
            };
            let slot = frame_slot(lane, top, frame.line_height, font_size);
            drawn.push(DrawnBreakpoint {
                row: row.buffer_row,
                glyph,
                bounds: layout.bounds(slot),
                // The accent, hare's fur.
                color: theme.debug_frame_arrow,
                // Over a breakpoint, whose red sits near the accent's
                // lightness, a cut in the ground keeps the arrow's shape.
                cut: mark.breakpoint.is_some().then_some(ground),
            });
        }
    }
    drawn
}

/// The host's glyphs to draw in the breakpoint lane, as the frame laid
/// them out ([`crate::view::lane_glyphs::lane_glyph_targets`]): Run and
/// Stop in the frame arrow's colour, a Bookmark in the editor's accent,
/// the caret's.
fn lane_glyphs(view: &EditorView) -> Vec<DrawnLaneGlyph> {
    use crate::LaneGlyphKind;
    let theme = &view.theme;
    (view.lane_glyphs.targets.iter())
        .map(|target| DrawnLaneGlyph {
            row: target.glyph.row,
            kind: target.glyph.kind,
            bounds: target.slot,
            color: match target.glyph.kind {
                LaneGlyphKind::Run | LaneGlyphKind::Stop => theme.debug_frame_arrow,
                LaneGlyphKind::Bookmark => theme.cursor,
            },
        })
        .collect()
}

/// With the debugger's handlers and the pointer over the breakpoint lane or
/// the line numbers, the hover tile behind its row's lane and number: from
/// the lane's left to the numbers' right, 16 px tall at 13 px code, centred
/// in the row's first display row.
fn number_tile(
    layout: &FrameLayout,
    view: &EditorView,
    hovered: bool,
    window: &Window,
) -> Option<(u32, Bounds<Pixels>, Hsla)> {
    if !hovered || !view.has_breakpoint_handlers() {
        return None;
    }
    let row = view.breakpoint_row_at(window.mouse_position())?;
    let frame = &layout.frame;
    let text = view.model.text();
    let shown = (frame.rows.iter())
        .find(|shown| shown.buffer_row == row && shown.start == text.row_start(row))?;
    let font_size = f32::from(view.theme.font_size);
    let column = crate::view::breakpoints::number_column(layout);
    let height = (16. * font_size / GUTTER_DESIGN_SIZE).round();
    let rect = Rect {
        x: column.x,
        y: frame.row_top(shown.row) + ((frame.line_height - height) / 2.).round(),
        width: column.width,
        height,
    };
    Some((row, layout.bounds(rect), view.theme.fold_hover))
}

/// A debugger band's edge's colour: the accent on the current line, muted
/// text on a caller frame's.
fn band_edge_color(theme: &EditorTheme, tint: fe_editor::decorations::Tint, cx: &App) -> Hsla {
    match tint {
        fe_editor::decorations::Tint::DebugFrame => fe_ui::ui_theme(cx).muted_text,
        _ => theme.debug_frame_arrow,
    }
}

/// Paints a debugger's glyph: a dot or a ring for a breakpoint, an arrow
/// pointing into the code for a frame, its strokes
/// [`fe_ui::glyph::STROKE`] wide at 13 px code.
fn paint_breakpoint(drawn: &DrawnBreakpoint, font_size: Pixels, window: &mut Window) {
    let scale = f32::from(font_size) / GUTTER_DESIGN_SIZE;
    let stroke = px((f32::from(fe_ui::glyph::STROKE) * scale).max(1.));
    let bounds = drawn.bounds;
    let radius = bounds.size.width / 2.;
    match drawn.glyph {
        BreakpointGlyph::Dot | BreakpointGlyph::Disabled => {
            window.paint_quad(fill(bounds, drawn.color).corner_radii(radius));
        }
        BreakpointGlyph::Ring => {
            let ring = outline(bounds, drawn.color, BorderStyle::Solid)
                .border_widths(stroke)
                .corner_radii(radius);
            window.paint_quad(ring);
        }
        BreakpointGlyph::CurrentArrow | BreakpointGlyph::CallerArrow => {
            let filled = drawn.glyph == BreakpointGlyph::CurrentArrow;
            let half = px(f32::from(fe_ui::glyph::HALF) * scale);
            let (left, top) = (bounds.left(), bounds.top());
            let (right, bottom) = (bounds.right(), bounds.bottom());
            let middle = bounds.center().y;
            // A body half the glyph long and as tall, then the point.
            let body = (half / 2.).min(bounds.size.height / 2.);
            let neck = left + (bounds.size.width / 2.);
            let points = [
                point(left, middle - body),
                point(neck, middle - body),
                point(neck, top),
                point(right, middle),
                point(neck, bottom),
                point(neck, middle + body),
                point(left, middle + body),
            ];
            let path = match filled {
                true => PathBuilder::fill(),
                false => PathBuilder::stroke(stroke),
            };
            let outline = |mut path: PathBuilder| {
                path.move_to(points[0]);
                for &at in &points[1..] {
                    path.line_to(at);
                }
                path.close();
                path.build().ok()
            };
            // The cut: a stroke of the ground centred on the outline, as
            // wide outside it as the cut, and as the outline's inside half.
            if let Some(ground) = drawn.cut {
                let cut = px((GUTTER_ARROW_CUT * scale).max(1.));
                let width = match filled {
                    true => cut * 2.,
                    false => stroke + cut * 2.,
                };
                if let Some(path) = outline(PathBuilder::stroke(width)) {
                    window.paint_path(path, ground);
                }
            }
            if let Some(path) = outline(path) {
                window.paint_path(path, drawn.color);
            }
        }
    }
}

/// How far a Bookmark's notch reaches up its foot, of the glyph's height.
const BOOKMARK_NOTCH: f32 = 0.3;

/// Paints a host's glyph in its slot, filled: Run a triangle pointing into
/// the code, Stop a square inset to a dot's weight, Bookmark a ribbon two
/// thirds as wide with a notch cut from its foot.
fn paint_lane_glyph(drawn: &DrawnLaneGlyph, window: &mut Window) {
    use crate::LaneGlyphKind;
    let bounds = drawn.bounds;
    let side = bounds.size.width;
    let path = |points: &[Point<Pixels>]| {
        let mut path = PathBuilder::fill();
        path.move_to(points[0]);
        for &at in &points[1..] {
            path.line_to(at);
        }
        path.close();
        path.build().ok()
    };
    let points: Vec<Point<Pixels>> = match drawn.kind {
        LaneGlyphKind::Run => {
            // As tall as the slot, its width the height of an equilateral
            // triangle's, centred.
            let width = (side * 0.87).round();
            let left = bounds.left() + ((side - width) / 2.).round();
            vec![
                point(left, bounds.top()),
                point(left + width, bounds.center().y),
                point(left, bounds.bottom()),
            ]
        }
        LaneGlyphKind::Stop => {
            // A square as wide as a dot reads as heavier: a twelfth in
            // from each side.
            let inset = (side / 12.).round();
            let square = Bounds::new(
                bounds.origin + point(inset, inset),
                size(side - inset * 2., side - inset * 2.),
            );
            window.paint_quad(fill(square, drawn.color).corner_radii(px(1.)));
            return;
        }
        LaneGlyphKind::Bookmark => {
            let width = (side * 2. / 3.).round();
            let left = bounds.left() + ((side - width) / 2.).round();
            let right = left + width;
            let notch = bounds.bottom() - bounds.size.height * BOOKMARK_NOTCH;
            vec![
                point(left, bounds.top()),
                point(right, bounds.top()),
                point(right, bounds.bottom()),
                point((left + right) / 2., notch),
                point(left, bounds.bottom()),
            ]
        }
    };
    if let Some(path) = path(&points) {
        window.paint_path(path, drawn.color);
    }
}

/// The host's glyph's side, of the problem column's width.
const GLYPH: f32 = 1.2;

/// The host's glyph, if its row's first display row is shown: the buffer
/// row, its bounds in window coordinates and its kind. It sits where the
/// row's dot would.
fn gutter_glyph(
    layout: &mut FrameLayout,
    view: &EditorView,
) -> Option<(u32, Bounds<Pixels>, GlyphKind)> {
    let GutterGlyph { row, kind } = view.gutter_glyph()?;
    let text = view.model.text();
    let frame = &layout.frame;
    let shown = (frame.rows.iter())
        .find(|shown| shown.buffer_row == row && shown.start == text.row_start(row))?;
    // Centred on the problem column, a little wider than it, whatever the
    // line height.
    let column = frame.problem_column;
    let side = (frame.line_height * 0.8).min(column.width * GLYPH).round();
    let rect = Rect {
        x: column.x + (column.width - side) / 2.,
        y: frame.row_top(shown.row) + (frame.line_height - side) / 2.,
        width: side,
        height: side,
    };
    Some((row, layout.bounds(rect), kind))
}

/// Where the host's overlay starts: the text area's left, at the bottom of
/// the last display row its anchor's row has in this frame, if it shows one.
fn overlay_origin(layout: &FrameLayout, view: &EditorView) -> Option<Point<Pixels>> {
    let row = u32::try_from(view.overlay_anchor_row()?).ok()?;
    let frame = &layout.frame;
    let shown = frame.rows.iter().rfind(|shown| shown.buffer_row == row)?;
    let rect = Rect {
        x: frame.text_left,
        y: frame.row_top(shown.row) + frame.line_height,
        width: 0.,
        height: 0.,
    };
    Some(layout.bounds(rect).origin)
}

/// A lightbulb in `bounds`: the glass, a neck and the base's two lines.
fn paint_lightbulb(bounds: Bounds<Pixels>, kind: GlyphKind, window: &mut Window) {
    let color: Hsla = match kind {
        GlyphKind::Lightbulb => rgb(0xFFCC00).into(),
        GlyphKind::LightbulbAutofix => rgb(0x3794FF).into(),
    };
    let side: f32 = bounds.size.width.into();
    let at = |x: f32, y: f32| bounds.origin + point(px(x * side), px(y * side));
    let mut path = PathBuilder::stroke(px((side / 12.).max(1.)));
    // The glass: most of a circle from the left shoulder over the top to
    // the right one, then the neck back to the left.
    let (cx, cy, r) = (0.5, 0.38, 0.3);
    let steps = 20;
    for step in 0..=steps {
        let angle = (235. - 290. * step as f32 / steps as f32).to_radians();
        let (x, y) = (cx + r * angle.cos(), cy - r * angle.sin());
        match step {
            0 => path.move_to(at(x, y)),
            _ => path.line_to(at(x, y)),
        }
    }
    path.line_to(at(0.58, 0.78));
    path.line_to(at(0.42, 0.78));
    path.line_to(at(cx - r * 0.57, cy + r * 0.82));
    path.move_to(at(0.42, 0.78));
    path.line_to(at(0.58, 0.78));
    path.move_to(at(0.43, 0.9));
    path.line_to(at(0.57, 0.9));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A hover tile's corner radius, of its side: the design's 4 px of 14.
const HOVER_TILE_RADIUS: f32 = 4. / 14.;

/// The closing up-chevron's box, of an open chevron's.
const CLOSING_CHEVRON: f32 = 0.75;

/// The hovered open fold's closing row's up-chevron, if that row's first
/// display row is shown and it has no fold toggle of its own: its buffer
/// row and its box, smaller than the header's, centred where the header's
/// is in its row.
fn closing_chevron(layout: &FrameLayout, text: &Text) -> Option<(u32, Bounds<Pixels>)> {
    let (_, closing) = layout.hovered_fold.as_ref()?.open.clone()?;
    let frame = &layout.frame;
    // A row heading a fold of its own, `} else {`, keeps its own chevron.
    if (frame.fold_toggles.iter()).any(|toggle| toggle.buffer_row == closing) {
        return None;
    }
    let shown = (frame.rows.iter())
        .find(|shown| shown.buffer_row == closing && shown.start == text.row_start(closing))?;
    let column = frame.fold_column;
    let side = (frame.fold_chevron * CLOSING_CHEVRON).round();
    let rect = Rect {
        x: column.x + (column.width - side) / 2.,
        y: frame.row_top(shown.row) + (frame.line_height - side) / 2.,
        width: side,
        height: side,
    };
    Some((closing, layout.bounds(rect)))
}

fn paint_chevron(chevron: Bounds<Pixels>, kind: ChevronKind, color: Hsla, window: &mut Window) {
    let [start, tip, end] = match kind {
        ChevronKind::Open => chevron_points(chevron, false),
        ChevronKind::Folded => chevron_points(chevron, true),
        ChevronKind::Closing => up_chevron_points(chevron),
    };
    let mut path = PathBuilder::stroke((chevron.size.width / 12.).max(px(1.)));
    path.move_to(start);
    path.line_to(tip);
    path.line_to(end);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// How opaque a block cursor is, over the cursor colour.
const BLOCK_ALPHA: f32 = 0.6;

/// How thick the underline under composed text is.
const COMPOSITION_UNDERLINE: f32 = 1.;

/// Vim's normal-mode cursor at each of `heads` on screen: a block over the
/// grapheme after it ([`block_rect`]).
fn block_carets(
    layout: &mut FrameLayout,
    text: &Text,
    heads: impl Iterator<Item = usize>,
) -> Vec<Bounds<Pixels>> {
    let blocks: Vec<Rect> = heads
        .filter_map(|head| block_rect(layout, text, head))
        .collect();
    blocks.into_iter().map(|rect| layout.bounds(rect)).collect()
}

/// A block over the grapheme after `head`, to the next grapheme boundary on
/// its display row, or one space wide at a line's end; `None` off screen.
/// Ghost text's inlay at `head` is left out: the block covers the buffer's
/// grapheme after it.
fn block_rect(layout: &mut FrameLayout, text: &Text, head: usize) -> Option<Rect> {
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ghost,
        ..
    } = layout;
    let row = frame.row_containing(head)?;
    let bar = frame.caret_bounds(head, long_rows, glyph_widths)?;
    let line = text.offset_to_point(head).row;
    let line_end = text.row_start(line) + text.row_len(line) as usize;
    // Measured on the head's row: a wrap point's caret is on the next.
    let inlay = match ghost.inlay_offset() == Some(head) {
        true => row.ghost_width(),
        false => 0.,
    };
    let next = next_grapheme(text, head, row.end.min(line_end));
    // In right-to-left text a grapheme's edges aren't the carets at its
    // ends: the block covers where it's painted.
    if inlay == 0.
        && let Some(painted) = next.and_then(|next| painted_extent(row, head..next))
        && painted.end > painted.start
    {
        let x = frame.view_x(painted.start);
        return Some(Rect {
            x,
            width: frame.view_x(painted.end) - x,
            ..bar
        });
    }
    // Past the hints at `head`: the block is on the character, not them.
    let start = frame.view_x(row.x_after_hints(head, long_rows, glyph_widths));
    let end = next
        .map(|next| frame.view_x(row.x_for_offset(next, long_rows, glyph_widths) - inlay))
        .filter(|&end| end > start);
    let width = end.map_or_else(|| glyph_widths.char_width(' '), |end| end - start);
    Some(Rect {
        x: start,
        width,
        ..bar
    })
}

/// Of a row with right-to-left text that shows the buffer bytes `range`,
/// where they're painted, from column 0: from the left of their leftmost
/// glyph to the right of their rightmost, past any hint before them.
fn painted_extent(row: &layout::RowLayout<Line>, range: Range<usize>) -> Option<Range<f64>> {
    row.line.bidi.as_ref()?;
    let shown = row.shown();
    if range.start < shown.start || range.end > shown.end {
        return None;
    }
    let from = row
        .expanded
        .to_display_after_hints(range.start - shown.start);
    let to = row.expanded.to_display(range.end - shown.start);
    let pieces = row.line.visual_ranges(from..to);
    let x = |x: f32| row.start_x() + f64::from(x);
    Some(x(pieces.first()?.start)..x(pieces.last()?.end))
}

/// The block over the grapheme after the caret of `composing`, drawn at
/// buffer offset `at` with its caret at byte `caret`, if this frame laid it
/// out: the composition's own next grapheme, or past its end the buffer's
/// after it ([`block_rect`]), one space wide at a line's end.
fn composition_block(
    layout: &mut FrameLayout,
    text: &Text,
    at: usize,
    composing: &str,
    caret: usize,
) -> Option<Bounds<Pixels>> {
    use unicode_segmentation::UnicodeSegmentation as _;
    let inlay = layout.frame.inlay?;
    let start = layout.inlay_bounds(caret..caret)?;
    let next =
        (composing.get(caret..)?.graphemes(true).next()).map(|grapheme| caret + grapheme.len());
    let width = match next {
        Some(next) => layout.inlay_bounds(caret..next)?.size.width,
        None => {
            // The block at `at` runs from before the composition to the end
            // of the buffer's grapheme after it.
            let block = block_rect(layout, text, at)?;
            let after = block.x + block.width - (inlay.x + inlay.width);
            match after > 0. {
                true => px(after),
                false => px(layout.glyph_widths.char_width(' ')),
            }
        }
    };
    Some(Bounds::new(start.origin, size(width, start.size.height)))
}

/// The frame's selection rects. In a vim visual mode, an empty row the
/// visual extent takes shows as one space wide, as nvim shows it, rather
/// than as the narrower mark of a selected line break; in a block, which
/// selects nothing on an empty row, if the block starts at column 0.
fn selection_rects(layout: &mut FrameLayout, view: &EditorView) -> Vec<Rect> {
    let mut rects = layout.frame.selections.clone();
    let model = &view.model;
    let text = model.text();
    let empty = |row: &fe_display::layout::RowLayout<_>| text.row_len(row.buffer_row) == 0;
    if !layout.frame.rows.iter().any(empty) {
        return rects;
    }
    let Some((anchor, cursor, block)) = view.vim.as_ref().and_then(|vim| {
        let block = vim.mode() == fe_vim::Mode::Visual(fe_vim::VisualKind::Block);
        Some((vim.visual_anchor(model)?, vim.visual_cursor(model)?, block))
    }) else {
        return rects;
    };
    let row_of = |offset: usize| text.offset_to_point(offset).row;
    let at_column_0 = |offset: usize| offset == text.row_start(row_of(offset));
    if block && !at_column_0(anchor) && !at_column_0(cursor) {
        return rects;
    }
    let rows = row_of(anchor.min(cursor))..=row_of(anchor.max(cursor));
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let space = glyph_widths.char_width(' ');
    for row in &frame.rows {
        if !rows.contains(&row.buffer_row) || !empty(row) {
            continue;
        }
        let Some(bar) = frame.caret_bounds(row.start, long_rows, glyph_widths) else {
            continue;
        };
        rects.retain(|rect| (rect.y - bar.y).abs() >= 0.5);
        rects.push(Rect {
            width: space,
            ..bar
        });
    }
    rects
}

/// The rects of the bracket pair at the caret: none unless the only
/// selection is a caret and the syntax tree is for the text drawn. A bracket
/// on a row that isn't shown, or in a fold, has none; the other still does.
fn bracket_rects(layout: &mut FrameLayout, view: &EditorView) -> Vec<Rect> {
    let model = &view.model;
    let selection = model.primary_selection();
    if !selection.range.is_empty() || model.selections().len() != 1 {
        return Vec::new();
    }
    let Some(syntax) = view
        .syntax
        .as_ref()
        .map(SyntaxDriver::syntax)
        .filter(|syntax| syntax.version() == model.snapshot().version())
        // An edited tree has its offsets moved but not its structure.
        .filter(|syntax| !syntax.needs_parse())
    else {
        return Vec::new();
    };
    let Some(pair) = fe_syntax::bracket_pair(syntax, selection.head()) else {
        return Vec::new();
    };
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    [pair.open, pair.close]
        .into_iter()
        .filter_map(|range| {
            let row = frame.row_containing(range.start)?;
            let left = frame.view_x(row.x_for_offset(range.start, long_rows, glyph_widths));
            let right = frame.view_x(row.x_for_offset(range.end, long_rows, glyph_widths));
            Some(Rect {
                x: left,
                y: frame.row_top(row.row),
                width: right - left,
                height: frame.line_height,
            })
        })
        .collect()
}

/// The most search matches painted in a frame.
pub(crate) const MAX_MATCHES: usize = 1_000;

/// The colours of the current search match and of the others, for vim's
/// matches and the find pattern's: the current one `find_match`, and the
/// others `find_match_other` while one is current, else `find_match` too.
fn match_colors(theme: &EditorTheme, current: bool) -> (Hsla, Hsla) {
    let others = match current {
        true => theme.find_match_other,
        false => theme.find_match,
    };
    (theme.find_match, others)
}

/// The corner radius of a find match's fill: the design's for find fills.
const MATCH_RADIUS: Pixels = px(2.);

/// The band of the find's scope: the selection's colour, fainter, as what
/// was selected when it was captured.
fn find_scope_color(theme: &EditorTheme) -> Hsla {
    theme.selection.opacity(0.4)
}

#[cfg(test)]
thread_local! {
    /// Overrides the highlight time limit on this thread.
    pub(crate) static TEST_LIMIT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    /// How many matches the last [`match_rects`] on this thread looked at.
    pub(crate) static CANDIDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many match ranges the last [`match_rects`] on this thread kept:
    /// those reaching the displayed part of their row.
    pub(crate) static FOUND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times [`current_match`] searched the text.
    pub(crate) static CURRENT_MATCH_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The rects of the search matches in the frame's displayed rows, at most
/// [`MAX_MATCHES`] of them, the first in view, of
/// [`EditorView::match_pattern`]: a vim search line's preview, else the
/// find pattern ([`EditorView::set_find`]) while one is set, else vim's
/// last search, none with vim off or after `:noh`. Folded rows aren't searched, and for vim's matches
/// off the displayed part of a wrapped or scrolled line don't use the
/// budget. A zero-width match is one space wide, as is a line break one
/// takes in ([`part_on_row`]).
///
/// Each displayed buffer row's matches are enumerated once, from the row's
/// start, keeping those that reach what's displayed of it: from the text
/// area's left edge on its first displayed row to the right edge on its
/// last. The find pattern's [`MAX_MATCHES`] go to those, for the whole
/// frame, so matches scrolled off don't use them. A vim pattern that spans
/// rows (`\n`, `\_s`) has the frame's matches found at once
/// ([`fe_vim::search::matches_across_until`]): one crossing rows paints
/// its part on each displayed row, from a match starting above the frame's
/// first row too, looked for as far back as the time limit allows.
///
/// The frame has one [`fe_vim::search::time_limit`] for all its rows. Once
/// it runs out the frame paints what it has and searches no more rows, and
/// the layout records the pattern and text version
/// ([`FrameLayout::highlight_ran_out`]): later frames search nothing and
/// paint no matches until an edit or a different pattern, so each key
/// doesn't spend the limit again.
///
/// The find pattern's matches are only those inside the find's scope, if it
/// has one ([`EditorView::find_scope`]), which alone use the budget; a row
/// shown outside it isn't searched.
fn match_rects(
    layout: &mut FrameLayout,
    view: &EditorView,
    current: Option<&Range<usize>>,
    deadline: &mut fe_vim::search::Deadline,
) -> Vec<(Rect, bool)> {
    // How many more ranges the frame may find: bounded for the find
    // pattern only.
    let previewed = view.previewed_pattern();
    let find = view.find_pattern().filter(|_| previewed.is_none());
    let clip = find.is_some();
    let scope = find.and_then(|_| view.find_scope());
    let (pattern, mut budget) = match find {
        Some(pattern) => (Some(pattern), MAX_MATCHES),
        None => (view.match_pattern(), usize::MAX),
    };
    let Some(pattern) = pattern else {
        return Vec::new();
    };
    let is_current = |range: &Range<usize>| current == Some(range);
    #[cfg(test)]
    CANDIDATES.with(|n| n.set(0));
    #[cfg(test)]
    FOUND.with(|n| n.set(0));
    let latched = (layout.highlight_ran_out.as_ref())
        .or_else(|| view.layout.as_ref()?.highlight_ran_out.as_ref());
    if latched
        .is_some_and(|(key, version)| key == pattern.regex_str() && *version == layout.version)
    {
        layout.highlight_ran_out = latched.cloned();
        return Vec::new();
    }
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let text = view.model.text();
    let space = glyph_widths.char_width(' ');
    let visible = frame.text_bounds();
    let version = layout.version;
    let mut latch = None;
    let mut rects = Vec::new();
    // A buffer row's matches that reach the text area on its displayed rows,
    // kept for its other wrapped rows: found once a frame, searched from the
    // row's start for its context but only as far as the last displayed part.
    let mut whole: Option<(u32, Vec<Range<usize>>)> = None;
    let edge = space;
    let (left_x, right_x) = (visible.x - edge, visible.x + visible.width + edge);
    // The part of the buffer row displayed from `frame.rows[ix]` on that
    // its matches must reach: from the text area's left edge on its first
    // displayed row to the right edge on its last.
    let shown = |ix: usize, long_rows: &mut LongRows, glyph_widths: &mut GlyphWidths| {
        let row = &frame.rows[ix];
        let last = frame.rows[ix..]
            .iter()
            .take_while(|next| next.buffer_row == row.buffer_row)
            .last()
            .unwrap_or(row);
        // Conservative at the right: a row that fits entirely reaches
        // its end, else one character past the hit-test offset, which
        // clamps a wrapped row's last character and rounds a tab down.
        let fits = frame.view_x(last.x_for_offset(last.end, long_rows, glyph_widths)) <= right_x;
        let mut at = |shown: &fe_display::layout::RowLayout<_>, x: f32| {
            let y = frame.row_top(shown.row) + frame.line_height / 2.;
            frame.offset_at(text, Vec2 { x, y }, long_rows, glyph_widths)
        };
        let start = at(row, left_x);
        let end = match fits {
            true => last.end,
            false => {
                let hit = at(last, right_x);
                text.clip_offset(hit + 1, fe_buffer::Bias::Right)
            }
        };
        start..end
    };
    // A pattern that spans rows has the frame's matches found at once, a
    // match crossing rows painting each displayed row's part, from one
    // starting above the frame's first row too.
    let across = pattern.spans_rows().then(|| {
        let rows: Vec<(u32, Range<usize>)> = (0..frame.rows.len())
            .filter(|&ix| ix == 0 || frame.rows[ix - 1].buffer_row != frame.rows[ix].buffer_row)
            .map(|ix| {
                (
                    frame.rows[ix].buffer_row,
                    shown(ix, long_rows, glyph_widths),
                )
            })
            .filter(|(_, shown)| {
                (scope.as_deref())
                    .is_none_or(|scope| EditorView::find_scope_window(text, scope, shown).is_some())
            })
            .collect();
        let mut all = fe_vim::search::matches_across_until(text, &rows, pattern, deadline);
        deadline.expired();
        if deadline.ran_out() {
            latch = Some((pattern.regex_str().to_string(), version));
        }
        if let Some(scope) = &scope {
            all.retain(|found| EditorView::in_find_scope(text, scope, found));
        }
        #[cfg(test)]
        FOUND.with(|n| n.set(n.get() + all.len()));
        all
    });
    'rows: for (ix, row) in frame.rows.iter().enumerate() {
        if across.is_none() && whole.as_ref().is_none_or(|(at, _)| *at != row.buffer_row) {
            if deadline.ran_out() {
                break;
            }
            let window = shown(ix, long_rows, glyph_widths);
            let all = match &scope {
                Some(scope) => match EditorView::find_scope_window(text, scope, &window) {
                    Some(window) => EditorView::scoped_on_row(
                        text,
                        row.buffer_row,
                        window,
                        pattern,
                        scope,
                        budget,
                        deadline,
                    ),
                    None => Vec::new(),
                },
                None => fe_vim::search::matches_reaching_until(
                    text,
                    row.buffer_row,
                    window,
                    pattern,
                    budget,
                    deadline,
                ),
            };
            // The clock is only read between regex calls, so a last call
            // that overran the limit is recorded here.
            deadline.expired();
            if deadline.ran_out() {
                latch = Some((pattern.regex_str().to_string(), version));
            }
            budget = budget.saturating_sub(all.len());
            #[cfg(test)]
            FOUND.with(|n| n.set(n.get() + all.len()));
            whole = Some((row.buffer_row, all));
        }
        let found = match &across {
            Some(all) => all.as_slice(),
            None => whole.as_ref().map_or(&[][..], |(_, all)| all.as_slice()),
        };
        // The matches ordered by position: from the first that reaches the
        // displayed part to the first that starts past it.
        let displayed = row.shown();
        let first = found.partition_point(|range| range.end < displayed.start);
        for range in found[first..]
            .iter()
            .take_while(|range| range.start <= displayed.end)
        {
            #[cfg(test)]
            CANDIDATES.with(|n| n.set(n.get() + 1));
            let Some((part, cell)) = part_on_row(range, row) else {
                continue;
            };
            let left = frame.view_x(row.x_for_offset(part.start, long_rows, glyph_widths));
            let width = frame.view_x(row.x_for_offset(part.end, long_rows, glyph_widths)) - left
                + if cell { space } else { 0. };
            // Off to a side of a scrolled line: not worth the budget.
            if left + width <= visible.x || left >= visible.x + visible.width {
                continue;
            }
            // The find pattern's are clipped to the text area; vim's
            // paint as they always have.
            let (left, width) = match clip {
                true => {
                    let right = (left + width).min(visible.x + visible.width);
                    let left = left.max(visible.x);
                    (left, right - left)
                }
                false => (left, width),
            };
            let rect = Rect {
                x: left,
                y: frame.row_top(row.row),
                width,
                height: frame.line_height,
            };
            rects.push((rect, is_current(range)));
            if rects.len() >= MAX_MATCHES {
                break 'rows;
            }
        }
    }
    layout.highlight_ran_out = latch;
    rects
}

/// The part of a search's match `range` that paints on displayed `row`, as
/// buffer offsets, and whether a cell one space wide paints past it: an
/// empty match's, at its offset, or the row's line break where the match
/// takes it in, which nvim highlights as a cell past the row's end (a blank
/// row's the only one). `None` with none of it on the row.
fn part_on_row<L>(
    range: &Range<usize>,
    row: &fe_display::layout::RowLayout<L>,
) -> Option<(Range<usize>, bool)> {
    if range.is_empty() {
        return row.contains(range.start).then(|| (range.clone(), true));
    }
    let (start, end) = (range.start.max(row.start), range.end.min(row.end));
    let line_break = row.last && range.start <= row.end && range.end > row.end;
    (start < end || line_break).then_some((start..end, line_break))
}

/// The rects of the find's scope ([`EditorView::find_scope`]) on the frame's
/// displayed rows, as [`part_on_row`] paints a match, clipped to the text area
/// as the find pattern's matches are.
fn find_scope_rects(layout: &mut FrameLayout, view: &EditorView) -> Vec<Rect> {
    let Some(scope) = view.find_scope() else {
        return Vec::new();
    };
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let space = glyph_widths.char_width(' ');
    let visible = frame.text_bounds();
    let mut rects = Vec::new();
    for row in &frame.rows {
        let first = scope.partition_point(|range| range.end < row.start);
        for range in scope[first..]
            .iter()
            .take_while(|range| range.start <= row.end)
        {
            let Some((part, cell)) = part_on_row(range, row) else {
                continue;
            };
            let start = frame.view_x(row.x_for_offset(part.start, long_rows, glyph_widths));
            let end = frame.view_x(row.x_for_offset(part.end, long_rows, glyph_widths))
                + if cell { space } else { 0. };
            let (left, right) = (start.max(visible.x), end.min(visible.x + visible.width));
            if left < right {
                rects.push(Rect {
                    x: left,
                    y: frame.row_top(row.row),
                    width: right - left,
                    height: frame.line_height,
                });
            }
        }
    }
    rects
}

/// The current search match ([`EditorView::match_pattern`]'s), in view or
/// not, but while a search line's preview shows its own
/// ([`current_match_rects`]): the match the primary selection is, as the
/// find bar selects the match it's on, or with vim on the one starting at
/// the caret, as nvim's CurSearch; as [`EditorView::find_count`] tells its
/// current one, an empty one too, but uncapped. The count tells it when it
/// has every match; else it's found on the candidate's own row, searched
/// from its start (from earlier rows too, for a pattern that spans rows) as
/// far as the candidate, so neither the viewport nor the count's cap decides
/// it. `None` past the search's time limit.
fn current_match(
    layout: &mut FrameLayout,
    view: &EditorView,
    deadline: &mut fe_vim::search::Deadline,
) -> Option<Range<usize>> {
    if view.previewed_pattern().is_some() {
        return None;
    }
    // The find's count, when it has them all, says without a search.
    if view.find_pattern().is_some()
        && let Some(count) = view.find_count()
        && !count.capped
    {
        let counted = view.find_counted()?;
        return count
            .current
            .and_then(|n| counted.get(n.checked_sub(1)?).cloned());
    }
    let pattern = view.match_pattern()?;
    let text = view.model.text();
    let selection = view.model.primary_selection();
    let vim = view.vim.is_some();
    let version = layout.version;
    let regex = pattern.regex_str();
    // A frame before ran out of time on this pattern and text: nothing is
    // searched until either changes, as the rows' matches aren't.
    let last = view.layout.as_ref();
    let latched = last.and_then(|last| last.highlight_ran_out.as_ref());
    if let Some((key, at)) = latched
        && key == regex
        && *at == version
    {
        layout.highlight_ran_out = latched.cloned();
        return None;
    }
    let key = CurrentMatchKey {
        pattern: regex.to_string(),
        version,
        selection: selection.range.clone(),
        head: selection.head(),
        vim,
    };
    let kept = last.and_then(|last| last.current_match_found.as_ref());
    let found = match kept.filter(|(asked, _)| *asked == key) {
        Some((_, found)) => found.clone(),
        None => {
            let found = search_current_match(text, &selection, vim, pattern, deadline);
            deadline.expired();
            if deadline.ran_out() {
                // So the rows' matches aren't searched this frame either,
                // nor anything in the frames after it.
                layout.highlight_ran_out = Some((regex.to_string(), version));
                return None;
            }
            found
        }
    };
    layout.current_match_found = Some((key, found.clone()));
    let found = found?;
    // A find's scope leaves out what's outside it.
    let scope = view.find_pattern().and_then(|_| view.find_scope());
    match scope {
        Some(scope) if !EditorView::in_find_scope(text, &scope, &found) => None,
        _ => Some(found),
    }
}

/// What [`current_match`] searched for: the pattern, the text, and the
/// selection it looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CurrentMatchKey {
    pattern: String,
    version: fe_buffer::Version,
    selection: Range<usize>,
    head: usize,
    vim: bool,
}

/// The frame's search budget: [`fe_vim::search::time_limit`], or a search
/// line preview's shorter one, which changes as the line is typed.
fn search_deadline(view: &EditorView) -> fe_vim::search::Deadline {
    let limit = fe_vim::search::time_limit();
    #[cfg(test)]
    let limit = TEST_LIMIT.with(|l| l.get()).unwrap_or(limit);
    let limit = match view.previewed_pattern() {
        Some(_) => limit.min(fe_vim::search_preview_limit()),
        None => limit,
    };
    fe_vim::search::Deadline::after(limit)
}

/// The match of `pattern` the primary `selection` is, or with vim on the
/// one starting at its head: searched on the candidate's row from its
/// start (from earlier rows too, for a pattern that spans rows) as far as
/// the candidate, within `deadline`.
fn search_current_match(
    text: &Text,
    selection: &fe_buffer::ResolvedSelection,
    vim: bool,
    pattern: &fe_vim::search::Pattern,
    deadline: &mut fe_vim::search::Deadline,
) -> Option<Range<usize>> {
    #[cfg(test)]
    CURRENT_MATCH_SEARCHES.with(|n| n.set(n.get() + 1));
    let start = match vim {
        true => selection.head(),
        false => selection.range.start,
    };
    let row = text.offset_to_point(start).row;
    // Up to the selection's end, or a character past the caret: what a
    // match starting there reaches.
    let window = match vim {
        true => start..text.clip_offset((start + 1).min(text.len()), fe_buffer::Bias::Right),
        false => selection.range.clone(),
    };
    let found = match pattern.spans_rows() {
        true => {
            let shown = [(row, window)];
            fe_vim::search::matches_across_until(text, &shown, pattern, deadline)
        }
        false => {
            fe_vim::search::matches_reaching_until(text, row, window, pattern, usize::MAX, deadline)
        }
    };
    found.into_iter().find(|found| match vim {
        true => found.start == start,
        false => *found == selection.range,
    })
}

/// The rects of the match a vim search line's preview shows
/// ([`EditorView::search_preview`]) on the frame's displayed rows: one per
/// row it covers, as [`part_on_row`] paints it.
fn current_match_rects(layout: &mut FrameLayout, view: &EditorView) -> Vec<Rect> {
    let Some(range) = view.search_preview() else {
        return Vec::new();
    };
    let FrameLayout {
        frame,
        long_rows,
        glyph_widths,
        ..
    } = layout;
    let space = glyph_widths.char_width(' ');
    frame
        .rows
        .iter()
        .filter_map(|row| {
            let (part, cell) = part_on_row(&range, row)?;
            let left = frame.view_x(row.x_for_offset(part.start, long_rows, glyph_widths));
            let width = frame.view_x(row.x_for_offset(part.end, long_rows, glyph_widths)) - left
                + if cell { space } else { 0. };
            Some(Rect {
                x: left,
                y: frame.row_top(row.row),
                width,
                height: frame.line_height,
            })
        })
        .collect()
}

/// What a pending vim jump paints, in frame coordinates.
pub(crate) struct JumpLayout {
    /// Over the text area, dimming it once `{c1}` is typed; `None` before,
    /// so the text the user reads to pick a target isn't dimmed.
    pub(crate) backdrop: Option<Rect>,
    /// In text order.
    pub(crate) labels: Vec<JumpLabelLayout>,
}

/// One label of a [`JumpLayout`]: a box over its target's char.
pub(crate) struct JumpLabelLayout {
    /// Its target's, for the tests.
    #[cfg(test)]
    pub(crate) offset: usize,
    pub(crate) rect: Rect,
    pub(crate) text: SharedString,
    pub(crate) state: JumpLabelState,
}

/// How opaque the backdrop of the theme's background is over the text: the
/// largest tenth that keeps body text at WCAG AA (4.5:1) in every bundled
/// theme (Dark 6.0, Light 4.59, Ember 6.6; 0.4 drops Light to 3.5), so the
/// text stays readable while the labels stand out.
const JUMP_BACKDROP_ALPHA: f32 = 0.3;

/// While vim has a jump pending, its labels on the frame's rows
/// ([`fe_vim::VimState::jump_overlay`]), each a block over its target's
/// char, and a backdrop once a char is typed. The rows are those the jump's
/// session takes from this frame's viewport ([`fe_vim::jump::view_rows`]).
/// At most [`MAX_MATCHES`] labels, live ones before concealed ones, so a jump over more targets still shows the labels it waits for.
/// `None` with no jump pending. Labels off to a side of a scrolled line are
/// left out.
fn jump_layout(layout: &mut FrameLayout, view: &EditorView) -> Option<JumpLayout> {
    let vim = view.vim.as_ref()?;
    let frame = &layout.frame;
    // What [`EditorView::viewport`] reports once this frame is drawn.
    let rows = match frame.rows.is_empty() {
        true => 0..0,
        false => {
            let viewport = fe_editor::commands::Viewport {
                top_row: view.model.display().row(frame.first_row).buffer_row,
                rows: frame.visible_rows(),
            };
            fe_vim::jump::view_rows(&view.model, viewport, Some(frame.first_row))
        }
    };
    let overlay = vim.jump_overlay(&view.model, rows)?;
    let text = view.model.text();
    let visible = frame.text_bounds();
    let mut labels: Vec<(usize, JumpLabelLayout)> = (overlay.labels.into_iter())
        .filter_map(|label| {
            let rect = block_rect(layout, text, label.offset)?;
            let beside = rect.x + rect.width <= visible.x || rect.x >= visible.x + visible.width;
            (!beside).then(|| {
                let layout = JumpLabelLayout {
                    #[cfg(test)]
                    offset: label.offset,
                    rect,
                    text: label.text.into(),
                    state: label.state,
                };
                (label.offset, layout)
            })
        })
        .collect();
    if labels.len() > MAX_MATCHES {
        // Stable: text order within each kind.
        labels.sort_by_key(|(_, label)| label.state == JumpLabelState::Concealed);
        labels.truncate(MAX_MATCHES);
        labels.sort_by_key(|&(offset, _)| offset);
    }
    let typed = vim.jump_query().is_some_and(|query| !query.is_empty());
    Some(JumpLayout {
        backdrop: typed.then(|| layout.frame.text_bounds()),
        labels: labels.into_iter().map(|(_, label)| label).collect(),
    })
}

/// One thing a pending jump painted, in window coordinates, for the tests.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum JumpPaint {
    Backdrop {
        bounds: Bounds<Pixels>,
        color: Hsla,
    },
    /// A label's box and its glyph's colour and weight, if it has one.
    Label {
        bounds: Bounds<Pixels>,
        fill: Hsla,
        glyph: Option<(Hsla, FontWeight)>,
    },
    /// A block caret, painted over the backdrop.
    BlockCaret {
        bounds: Bounds<Pixels>,
    },
}

#[cfg(test)]
thread_local! {
    /// What the last frame painted on this thread for a pending jump, in
    /// order.
    pub(crate) static JUMP_PAINTS: std::cell::RefCell<Vec<JumpPaint>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A pending jump over the text: the backdrop, if any, then each label, an
/// opaque box with its glyph in bold in the theme's `jump_label_foreground`.
/// A live label's box is `jump_label`; a concealed one's is
/// `jump_label_preview`, with no glyph.
fn paint_jump(
    backdrop: Option<Bounds<Pixels>>,
    labels: &[(Bounds<Pixels>, SharedString, JumpLabelState)],
    theme: &EditorTheme,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(backdrop) = backdrop {
        let color = theme.background.opacity(JUMP_BACKDROP_ALPHA);
        window.paint_quad(fill(backdrop, color));
        #[cfg(test)]
        JUMP_PAINTS.with(|paints| {
            paints.borrow_mut().push(JumpPaint::Backdrop {
                bounds: backdrop,
                color,
            })
        });
    }
    let font = Font {
        weight: FontWeight::BOLD,
        ..theme.font()
    };
    for (rect, label, state) in labels {
        let fill_color = match state {
            JumpLabelState::Live => theme.jump_label,
            JumpLabelState::Concealed => theme.jump_label_preview,
        };
        window.paint_quad(fill(*rect, fill_color));
        let glyph = (*state != JumpLabelState::Concealed)
            .then_some((theme.jump_label_foreground, font.weight));
        #[cfg(test)]
        JUMP_PAINTS.with(|paints| {
            paints.borrow_mut().push(JumpPaint::Label {
                bounds: *rect,
                fill: fill_color,
                glyph,
            })
        });
        let Some((color, _)) = glyph else {
            continue;
        };
        let run = TextRun {
            len: label.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(label.clone(), theme.font_size, &[run], None);
        line.paint(
            rect.origin,
            rect.size.height,
            TextAlign::Center,
            Some(rect.size.width),
            window,
            cx,
        )
        .ok();
    }
}

/// The start of the grapheme `offset` is in, no further back than
/// `row_start` or [`MAX_CLUSTER_BYTES`].
fn grapheme_start(text: &Text, offset: usize, row_start: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation as _;
    let from = text.clip_offset(
        offset.saturating_sub(MAX_CLUSTER_BYTES).max(row_start),
        fe_buffer::Bias::Left,
    );
    let to = text.clip_offset(offset + 1, fe_buffer::Bias::Right);
    let slice = text.slice_to_string(from..to);
    slice
        .grapheme_indices(true)
        .map(|(ix, _)| from + ix)
        .take_while(|&start| start <= offset)
        .last()
        .unwrap_or(offset)
}

/// The grapheme boundary after `offset`, if it's before `line_end`. A
/// cluster longer than [`MAX_CLUSTER_BYTES`] ends there.
fn next_grapheme(text: &Text, offset: usize, line_end: usize) -> Option<usize> {
    use unicode_segmentation::UnicodeSegmentation as _;
    if offset >= line_end {
        return None;
    }
    let end = text.clip_offset(
        (offset + MAX_CLUSTER_BYTES).min(line_end),
        fe_buffer::Bias::Left,
    );
    let slice = text.slice_to_string(offset..end);
    let grapheme = slice.graphemes(true).next()?;
    Some(offset + grapheme.len())
}

/// `inlay` in its colour, in the plain face.
fn plain_inlay(inlay: layout::Inlay<Hsla>) -> layout::Inlay<SpanStyle> {
    layout::Inlay {
        offset: inlay.offset,
        text: inlay.text,
        style: SpanStyle::plain(inlay.style),
    }
}

/// The buffer rows in `rows` that head a fold candidate of the syntax tree.
fn fold_headers(
    syntax: Option<&Syntax>,
    server_folds: Option<&[RangeInclusive<u32>]>,
    rows: Range<u32>,
) -> Vec<u32> {
    if let Some(ranges) = server_folds {
        return crate::server_folds::ranges_in(ranges, rows)
            .into_iter()
            .map(|range| *range.start())
            .collect();
    }
    let Some(syntax) = syntax else {
        return Vec::new();
    };
    let mut headers: Vec<u32> = fe_syntax::fold_ranges(syntax, rows)
        .into_iter()
        .map(|range| *range.start())
        .collect();
    headers.dedup();
    headers
}

/// The highlights in `range` that the theme colours or sets in a face of
/// their own (where `S` draws faces), with bracket pairs in their depth's
/// colour over them when the theme colours pairs, and the `Foreground`
/// colours over those.
fn styled_highlights<S: HighlightStyle>(
    syntax: Option<&Syntax>,
    theme: &EditorTheme,
    unnecessary: &[Range<usize>],
    foreground: &[StyledSpan<S>],
    range: Range<usize>,
) -> Vec<StyledSpan<S>> {
    let (highlights, markup) = match syntax {
        Some(syntax) => {
            let highlights = syntax.checked_highlights(range.clone());
            (highlights.spans, highlights.markup)
        }
        None => Default::default(),
    };
    let faces = nested_faces(highlights, &markup, theme);
    // Markup's faces, which the colours laid over them below keep.
    let marked: Vec<_> = match S::FACES {
        true => (faces.iter())
            .filter_map(|face| Some((face.range.clone(), face.face.filter(|_| face.markup)?)))
            .collect(),
        false => Vec::new(),
    };
    let spans: Vec<_> = (faces.into_iter())
        .filter_map(|face| {
            Some(StyledSpan {
                style: S::styled(face.color, face.face, theme.foreground)?,
                range: face.range,
            })
        })
        .collect();
    let spans = bold_definitions(spans, syntax, theme, &range);
    let spans = match syntax {
        Some(syntax) if theme.bracket_pair_colors => {
            // In its depth's colour, keeping the face and line the theme
            // gives the bracket's capture.
            let brackets: Vec<_> = fe_syntax::bracket_depths(syntax, range.clone())
                .into_iter()
                .map(|bracket| {
                    let color = theme.bracket_color(bracket.depth);
                    let under = spans.partition_point(|span| span.range.end <= bracket.range.start);
                    let style = match spans.get(under) {
                        Some(span) if span.range.start <= bracket.range.start => {
                            span.style.with_color(color)
                        }
                        _ => S::plain(color),
                    };
                    StyledSpan {
                        style,
                        range: bracket.range,
                    }
                })
                .collect();
            over(spans, brackets)
        }
        _ => spans,
    };
    let spans = over(spans, clipped(foreground, &range));
    // A `Foreground` decoration over markup colours it, in markup's face:
    // a doc comment's semantic token, or a TODO in struck text.
    let spans = with_faces(spans, &marked);
    if unnecessary.is_empty() {
        return spans;
    }
    fade_spans(spans, unnecessary, &range, S::plain(theme.foreground))
}

/// A piece of text's colour and face from its highlights.
struct Face {
    range: Range<usize>,
    color: Option<Hsla>,
    face: Option<fe_config::FontStyle>,
    /// Whether it's text in markup, which takes markup's faces.
    markup: bool,
}

/// Whether text highlighted `highlight` takes the faces of the markup
/// around it: markup's own ([`fe_syntax::Highlight::is_markup`]), and an
/// escaped character, which is text in it (`\!` in `~~a \! b~~`). Not its
/// delimiters, which are punctuation, nor code.
fn takes_markup_faces(highlight: fe_syntax::Highlight) -> bool {
    highlight.is_markup() || highlight.name() == "escape"
}

/// Each of `spans` in its highlight's colour and face, and text in markup
/// ([`takes_markup_faces`]) in the faces of the `markup` captures around it
/// too: emphasis in strong text is bold and italic, in emphasis's colour,
/// and strong text in a heading or a strikethrough is bold and that. A span
/// that markup covers only part of is cut where it starts or ends.
fn nested_faces(
    spans: Vec<fe_syntax::HighlightSpan>,
    markup: &[fe_syntax::HighlightSpan],
    theme: &EditorTheme,
) -> Vec<Face> {
    let mut faces: Vec<Face> = Vec::with_capacity(spans.len());
    // The markup starting before the span, less what ended before it: the
    // spans are sorted, so what ends before one ends before the rest.
    let mut next = 0;
    let mut open: Vec<(Range<usize>, fe_config::FontStyle)> = Vec::new();
    for span in spans {
        let (color, own) = theme.capture_style(span.highlight);
        let in_markup = takes_markup_faces(span.highlight);
        if !in_markup || markup.is_empty() {
            faces.push(Face {
                range: span.range,
                color,
                face: own,
                markup: in_markup,
            });
            continue;
        }
        while let Some(capture) = markup.get(next)
            && capture.range.start < span.range.end
        {
            if let (_, Some(style)) = theme.capture_style(capture.highlight) {
                open.push((capture.range.clone(), style));
            }
            next += 1;
        }
        open.retain(|(range, _)| range.end > span.range.start);
        let around = |piece: &Range<usize>| {
            (open.iter())
                .filter(|(range, _)| range.start <= piece.start && piece.end <= range.end)
                .fold(own, |face, (_, style)| {
                    Some(face.map_or(*style, |face| face.union(*style)))
                })
        };
        // Cut where markup starts or ends inside the span: a host's capture
        // over part of a layer's.
        let mut cuts: Vec<usize> = (open.iter())
            .flat_map(|(range, _)| [range.start, range.end])
            .filter(|at| span.range.start < *at && *at < span.range.end)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let mut start = span.range.start;
        for end in cuts.into_iter().chain([span.range.end]) {
            let piece = start..end;
            let face = around(&piece);
            match faces.last_mut() {
                Some(last)
                    if last.range.end == piece.start
                        && last.markup
                        && last.color == color
                        && last.face == face =>
                {
                    last.range.end = piece.end;
                }
                _ => faces.push(Face {
                    range: piece,
                    color,
                    face,
                    markup: true,
                }),
            }
            start = end;
        }
    }
    faces
}

/// `spans` with each part inside one of `faces`' ranges (sorted, apart) in
/// that face as well as its own, keeping its colour.
fn with_faces<S: HighlightStyle>(
    spans: Vec<StyledSpan<S>>,
    faces: &[(Range<usize>, fe_config::FontStyle)],
) -> Vec<StyledSpan<S>> {
    if faces.is_empty() {
        return spans;
    }
    let mut out = Vec::with_capacity(spans.len());
    let mut first = 0;
    for span in spans {
        while faces
            .get(first)
            .is_some_and(|(range, _)| range.end <= span.range.start)
        {
            first += 1;
        }
        let mut start = span.range.start;
        for (range, face) in faces[first..]
            .iter()
            .take_while(|(range, _)| range.start < span.range.end)
        {
            let (from, to) = (range.start.max(start), range.end.min(span.range.end));
            if start < from {
                out.push(StyledSpan {
                    range: start..from,
                    style: span.style,
                });
            }
            out.push(StyledSpan {
                range: from..to,
                style: span.style.with_face(*face),
            });
            start = to;
        }
        if start < span.range.end {
            out.push(StyledSpan {
                range: start..span.range.end,
                style: span.style,
            });
        }
    }
    out
}

thread_local! {
    // How many times, and over which bytes last, the outline was asked for
    // definition names on this thread, for tests of that work.
    static DEFINITION_LOOKUPS: std::cell::Cell<(usize, Range<usize>)> =
        const { std::cell::Cell::new((0, 0..0)) };
}

/// `spans` with the names of the functions defined in `range` in the bold
/// face when the theme gives `function.definition` one: each keeps the
/// colour it has, or the foreground where no span colours it. The names are
/// the outline's, found over `range` alone; none while the language has no
/// outline query or its tree is behind the text.
fn bold_definitions<S: HighlightStyle>(
    spans: Vec<StyledSpan<S>>,
    syntax: Option<&Syntax>,
    theme: &EditorTheme,
    range: &Range<usize>,
) -> Vec<StyledSpan<S>> {
    let Some(syntax) = syntax.filter(|_| S::FACES) else {
        return spans;
    };
    let Some(highlight) = fe_syntax::Highlight::from_capture("function.definition") else {
        return spans;
    };
    if !theme
        .capture_style(highlight)
        .1
        .is_some_and(|face| face.bold)
    {
        return spans;
    }
    DEFINITION_LOOKUPS.with(|lookups| {
        let (count, _) = lookups.take();
        lookups.set((count + 1, range.clone()));
    });
    let Ok(names) = fe_syntax::definition_names(syntax, range.clone()) else {
        return spans;
    };
    let plain = S::plain(theme.foreground);
    let mut out = Vec::with_capacity(spans.len() + names.len() * 2);
    let mut rest = spans.into_iter();
    // The span being walked, which may reach past one name into the next.
    let mut current = rest.next();
    for name in names {
        while let Some(span) = current.take() {
            if span.range.end <= name.start {
                out.push(span);
                current = rest.next();
                continue;
            }
            current = Some(span);
            break;
        }
        let mut at = name.start;
        while current
            .as_ref()
            .is_some_and(|span| span.range.start < name.end)
        {
            let span = current.take().expect("checked");
            if span.range.start < at {
                out.push(StyledSpan {
                    range: span.range.start..at,
                    style: span.style,
                });
            } else if at < span.range.start {
                out.push(StyledSpan {
                    range: at..span.range.start,
                    style: plain.bold(),
                });
            }
            let end = span.range.end.min(name.end);
            out.push(StyledSpan {
                range: span.range.start.max(at)..end,
                style: span.style.bold(),
            });
            at = end;
            if end < span.range.end {
                current = Some(StyledSpan {
                    range: end..span.range.end,
                    style: span.style,
                });
                break;
            }
            current = rest.next();
        }
        if at < name.end {
            out.push(StyledSpan {
                range: at..name.end,
                style: plain.bold(),
            });
        }
    }
    out.extend(current);
    out.extend(rest);
    out
}

/// The colours of the `Foreground` decorations among `decorations`, in paint
/// order, sorted and non-overlapping, later decorations winning where they
/// overlap. A name the theme doesn't colour is the foreground; one outside
/// our vocabulary is left out.
fn foreground_spans(
    decorations: &[fe_editor::decorations::Decoration],
    theme: &EditorTheme,
) -> Vec<StyledSpan<Hsla>> {
    styled_foreground_spans(decorations, theme)
}

/// [`foreground_spans`] in `S`: in the face the theme gives each name too,
/// where `S` draws faces.
fn styled_foreground_spans<S: HighlightStyle>(
    decorations: &[fe_editor::decorations::Decoration],
    theme: &EditorTheme,
) -> Vec<StyledSpan<S>> {
    let mut out: Vec<StyledSpan<S>> = Vec::new();
    for decoration in decorations {
        let DecorationKind::Foreground(name) = &decoration.kind else {
            continue;
        };
        if decoration.range.is_empty() {
            continue;
        }
        // A name the theme leaves to the foreground (`variable`) still
        // overrides the colour under it, as the string around `{error}`.
        let Some(highlight) = fe_syntax::Highlight::from_capture(name) else {
            continue;
        };
        let (style, face) = theme.capture_style(highlight);
        // A coloured name the theme doesn't style itself (`comment.todo`
        // under a theme with only `comment`) takes its parent's colour. For
        // a decoration with a tint of its own, that is no colour: it falls
        // back to the tint.
        let unstyled = decoration.tint != fe_editor::decorations::Tint::Muted
            && name.rsplit_once('.').is_some_and(|(parent, _)| {
                fe_syntax::Highlight::from_capture(parent)
                    .is_some_and(|parent| theme.syntax_color(parent) == style)
            });
        let color = match unstyled {
            true => decorations::tint_color(theme, decoration.tint),
            false => style.unwrap_or(theme.foreground),
        };
        let span = StyledSpan {
            style: S::styled(Some(color), face, theme.foreground).unwrap_or(S::plain(color)),
            range: decoration.range.clone(),
        };
        match out.last() {
            Some(last) if last.range.end > span.range.start => out = over(out, [span]),
            _ => out.push(span),
        }
    }
    out
}

/// The ranges the `Strikethrough` decorations among `decorations` cover,
/// sorted and merged.
pub(super) fn struck_ranges(
    decorations: &[fe_editor::decorations::Decoration],
) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = (decorations.iter())
        .filter(|decoration| {
            decoration.kind == DecorationKind::Strikethrough && !decoration.range.is_empty()
        })
        .map(|decoration| decoration.range.clone())
        .collect();
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// The part of the sorted, non-overlapping `spans` within `range`.
fn clipped<S: Copy>(spans: &[StyledSpan<S>], range: &Range<usize>) -> Vec<StyledSpan<S>> {
    let first = spans.partition_point(|span| span.range.end <= range.start);
    spans[first..]
        .iter()
        .take_while(|span| span.range.start < range.end)
        .map(|span| StyledSpan {
            style: span.style,
            range: span.range.start.max(range.start)..span.range.end.min(range.end),
        })
        .collect()
}

/// `spans` with `top` laid over them, cutting them where they overlap. Both
/// are sorted and non-overlapping, and so is the result.
fn over<S: Copy>(
    spans: Vec<StyledSpan<S>>,
    top: impl IntoIterator<Item = StyledSpan<S>>,
) -> Vec<StyledSpan<S>> {
    let mut top = top.into_iter().peekable();
    let mut merged = Vec::with_capacity(spans.len());
    // Where the last span laid over them ends: a span it crosses is cut
    // short there, or dropped.
    let mut covered = 0;
    for span in spans {
        let mut start = span.range.start.max(covered);
        while let Some(above) = top.next_if(|above| above.range.start < span.range.end) {
            if above.range.start > start {
                merged.push(StyledSpan {
                    range: start..above.range.start,
                    style: span.style,
                });
            }
            covered = covered.max(above.range.end);
            start = start.max(above.range.end);
            merged.push(above);
        }
        if start < span.range.end {
            merged.push(StyledSpan {
                range: start..span.range.end,
                style: span.style,
            });
        }
    }
    merged.extend(top);
    merged
}

impl EditorView {
    /// The spans the editor draws the text in over `range`, as a frame
    /// styles them but for the decorations: for tests of the faces.
    #[doc(hidden)]
    pub fn styled_spans(&self, range: Range<usize>) -> Vec<(Range<usize>, SpanStyle)> {
        let syntax = self.syntax().filter(|syntax| !syntax.failed());
        styled_highlights::<SpanStyle>(syntax, &self.theme, &[], &[], range)
            .into_iter()
            .map(|span| (span.range, span.style))
            .collect()
    }

    /// [`Self::styled_spans`] with the decorations over `range` laid on them
    /// as a frame lays them: `Foreground` colours, and strikes for
    /// `Strikethrough` decorations and deprecated code. Not faded.
    #[doc(hidden)]
    pub fn decorated_spans(&self, range: Range<usize>) -> Vec<(Range<usize>, SpanStyle)> {
        let syntax = self.syntax().filter(|syntax| !syntax.failed());
        let decorations = self.model.decorations(range.clone());
        let foreground = styled_foreground_spans(&decorations, &self.theme);
        let spans =
            styled_highlights::<SpanStyle>(syntax, &self.theme, &[], &foreground, range.clone());
        let deprecated = deprecated_ranges(&self.model.diagnostics());
        let struck = merged_ranges(struck_ranges(&decorations), &deprecated);
        let text = SpanStyle::plain(self.theme.foreground);
        strike_spans(spans, &struck, &range, text)
            .into_iter()
            .map(|span| (span.range, span.style))
            .collect()
    }

    /// How many times the outline was asked for definition names on this
    /// thread, and over which bytes last.
    #[doc(hidden)]
    pub fn definition_lookups() -> (usize, Range<usize>) {
        DEFINITION_LOOKUPS.with(|lookups| {
            let (count, range) = lookups.take();
            lookups.set((count, range.clone()));
            (count, range)
        })
    }

    /// The colour the last frame drew the text at buffer `offset` in: None
    /// before the first frame, or when `offset` wasn't drawn.
    pub fn drawn_color(&self, offset: usize) -> Option<Hsla> {
        let frame = &self.layout.as_ref()?.frame;
        let row = frame
            .rows
            .iter()
            .find(|row| row.shown().contains(&offset))?;
        let shown = row.shown();
        row.line
            .color_at(row.expanded.to_display(offset - shown.start))
    }

    /// The font the last frame drew the glyph at buffer `offset` in: None
    /// before the first frame, or when no glyph there was drawn.
    pub fn drawn_font_id(&self, offset: usize) -> Option<FontId> {
        let frame = &self.layout.as_ref()?.frame;
        let row = (frame.rows.iter()).find(|row| row.shown().contains(&offset))?;
        let index = row.expanded.to_display(offset - row.shown().start);
        (row.line.layout.runs.iter())
            .find(|run| run.glyphs.iter().any(|glyph| glyph.index == index))
            .map(|run| run.font_id)
    }

    /// The glyphs the last frame laid out on the row of buffer `offset`:
    /// each one's byte of the row and x from the row's start. A cursive
    /// span's are there too, see-through under its cursive face.
    #[doc(hidden)]
    pub fn drawn_glyph_xs(&self, offset: usize) -> Vec<(usize, f32)> {
        let Some(row) = self.drawn_row(offset) else {
            return Vec::new();
        };
        (row.line.layout.runs.iter())
            .flat_map(|run| &run.glyphs)
            .map(|glyph| (glyph.index, f32::from(glyph.position.x)))
            .collect()
    }

    /// The spans the last frame drew in a cursive face over the row of
    /// buffer `offset`: each one's x from the row's start, the size it was
    /// shaped at, and the fonts of its glyphs.
    #[doc(hidden)]
    pub fn drawn_cursive(&self, offset: usize) -> Vec<(f32, Pixels, Vec<FontId>)> {
        let Some(row) = self.drawn_row(offset) else {
            return Vec::new();
        };
        (row.line.cursive_spans().into_iter())
            .map(|(x, layout)| {
                let fonts = (layout.runs.iter()).map(|run| run.font_id).collect();
                (f32::from(x), layout.font_size, fonts)
            })
            .collect()
    }

    /// The row of the last frame that shows buffer `offset`.
    fn drawn_row(&self, offset: usize) -> Option<&layout::RowLayout<Line>> {
        let frame = &self.layout.as_ref()?.frame;
        (frame.rows.iter()).find(|row| row.shown().contains(&offset))
    }

    /// The lines the last frame drew through struck text, a box each in
    /// window coordinates: one per run of struck glyphs on a row, whatever
    /// struck them.
    #[doc(hidden)]
    pub fn drawn_strikes(&self) -> Vec<Bounds<Pixels>> {
        self.layout.as_ref().map(struck_boxes).unwrap_or_default()
    }

    /// The last frame's drawing of the text at buffer `offset`: the x, from
    /// its row's start, of its glyph, and whether a line was drawn through
    /// it. None when `offset` wasn't drawn.
    #[doc(hidden)]
    pub fn drawn_strike(&self, offset: usize) -> Option<(f32, bool)> {
        let frame = &self.layout.as_ref()?.frame;
        let row = (frame.rows.iter()).find(|row| row.shown().contains(&offset))?;
        let index = row.expanded.to_display(offset - row.shown().start);
        let mut end = 0;
        let struck = row.line.decorations.iter().find_map(|run| {
            end += run.len as usize;
            (index < end).then_some(run.strikethrough.is_some())
        })?;
        Some((row.line.x_for_index(index), struck))
    }
}

/// The columns, each `space` wide, of an unwrapped row that `text_width`
/// shows once scrolled `scroll_x` right; `None` if a space has no width.
fn visible_columns(scroll_x: f32, text_width: f32, space: f32) -> Option<Range<u32>> {
    if space <= 0. {
        return None;
    }
    let left = (scroll_x / space).round().max(0.) as u32;
    let width = (text_width / space).floor().max(1.) as u32;
    Some(left..left + width)
}

#[cfg(test)]
mod foreground_spans_tests;
#[cfg(test)]
mod highlight_limit_tests;
#[cfg(test)]
mod scroll_jump_shape_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod jump_tests;

#[cfg(test)]
mod jump_style_tests;

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
mod jump_wrap_tests;

#[cfg(test)]
mod bracket_tests;

/// T1550 F5: the current match's search ([`current_match`]) shares the
/// frame's time limit and its latch: once a frame has run out on a
/// pattern and text, later frames search nothing for it, however the
/// caret moves, on one row or across rows.
#[cfg(test)]
mod current_match_limit_tests {
    use std::time::Duration;

    use fe_buffer::Buffer;
    use fe_command::Invocation;
    use fe_editor::EditorModel;
    use fe_test_support::draw_frame;
    use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

    use super::{CURRENT_MATCH_SEARCHES, TEST_LIMIT};
    use crate::{EditorTheme, EditorView, commands::RunCommand, init, set_vim_enabled};

    fn editor<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
    ) -> (Entity<EditorView>, &'a mut VisualTestContext) {
        cx.update(init);
        let text = text.to_owned();
        let (view, cx) = cx.add_window_view(move |_, cx| {
            EditorView::new(
                EditorModel::new(Buffer::new(&text), None),
                EditorTheme::default_dark(cx),
                cx,
            )
        });
        cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
        cx.update(|_, cx| set_vim_enabled(cx, true));
        cx.run_until_parked();
        (view, cx)
    }

    fn search(pattern: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("/");
        let invocation = Invocation::of("vim.command_line_submit")
            .unwrap()
            .args(serde_json::json!({ "text": pattern }));
        cx.update(|window, cx| window.dispatch_action(Box::new(RunCommand(invocation)), cx));
        cx.run_until_parked();
    }

    fn searches() -> usize {
        CURRENT_MATCH_SEARCHES.with(|n| n.replace(0))
    }

    /// Runs out on the first frame with the caret late in a long row, then
    /// counts the current match's searches over frames that move it.
    fn latched_after_running_out(pattern: &str, text: &str, cx: &mut TestAppContext) {
        let (view, cx) = editor(cx, text);
        search(pattern, cx);
        cx.simulate_keystrokes("$");
        // Forget any frame the keys drew, and give this one no time at all.
        view.update(cx, |view, _| {
            let layout = view.layout.as_mut().unwrap();
            layout.highlight_ran_out = None;
            layout.current_match_found = None;
        });
        TEST_LIMIT.with(|l| l.set(Some(Duration::ZERO)));
        searches();
        draw_frame(cx);
        assert_eq!(searches(), 1, "the first frame searches");
        let latched = view.read_with(cx, |view, _| {
            view.layout.as_ref().unwrap().highlight_ran_out.is_some()
        });
        assert!(latched, "and runs out");
        // Plenty of time from now on: only the latch keeps frames from
        // searching.
        TEST_LIMIT.with(|l| l.set(Some(Duration::from_secs(3600))));
        for keys in ["h", "h", "0", "$"] {
            cx.simulate_keystrokes(keys);
            draw_frame(cx);
            draw_frame(cx);
        }
        assert_eq!(searches(), 0, "nothing searched after running out");
        // An edit lifts the latch.
        view.update(cx, |view, _| view.model_mut().insert("b"));
        draw_frame(cx);
        assert_eq!(searches(), 1);
        TEST_LIMIT.with(|l| l.set(None));
    }

    #[gpui::test]
    fn one_row(cx: &mut TestAppContext) {
        let text = format!("{}\n", "a".repeat(5_000)).repeat(3);
        latched_after_running_out(r"a.*z\|a", &text, cx);
    }

    #[gpui::test]
    fn across_rows(cx: &mut TestAppContext) {
        let text = format!("{}\n", "a".repeat(5_000)).repeat(3);
        latched_after_running_out(r"a\_.*z\|a", &text, cx);
    }

    /// Unlatched, the found match is kept while the pattern, the text and
    /// the selection stay, so a frame that changes none of them searches
    /// nothing.
    #[gpui::test]
    fn kept_while_nothing_changes(cx: &mut TestAppContext) {
        let (_view, cx) = editor(cx, "ab ab ab\n");
        search("ab", cx);
        draw_frame(cx);
        searches();
        draw_frame(cx);
        draw_frame(cx);
        assert_eq!(searches(), 0);
        cx.simulate_keystrokes("w");
        draw_frame(cx);
        assert_eq!(searches(), 1);
    }
}

/// T1894 F1: the frame arrow's cut over a breakpoint is the ground the lane
/// is painted with, a proposal's band of old rows across the gutter too.
#[cfg(test)]
mod arrow_cut_tests {
    use std::{cell::RefCell, rc::Rc};

    use fe_buffer::{Buffer, Origin, ProposedChange};
    use fe_editor::EditorModel;
    use fe_test_support::draw;
    use gpui::{Focusable as _, TestAppContext};

    use crate::{
        BreakpointGlyph, BreakpointMark, BreakpointState, EditorTheme, EditorView, FrameArrow, init,
    };

    #[gpui::test]
    fn the_cut_over_a_proposals_band_is_the_band_over_the_ground(cx: &mut TestAppContext) {
        const TEXT: &str = "r0\nr1\nr2\nr3\n";
        cx.update(init);
        let (view, cx) = cx.add_window_view(|_, cx| {
            let model = EditorModel::new(Buffer::new(TEXT), None);
            EditorView::new(model, EditorTheme::default_dark(cx), cx)
        });
        cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
        // Row 2 deleted by a proposal, the caret on row 0; a breakpoint and
        // the arrow on rows 1 and 2.
        view.update(cx, |view, cx| {
            let ai = Origin::Ai {
                agent: "agent".into(),
                session: "session".into(),
            };
            let snapshot = view.model().snapshot();
            let proposed = "r0\nr1\nr3\n";
            let proposal = ProposedChange::from_text(snapshot, 0..TEXT.len(), proposed, ai);
            view.set_proposals(vec![Rc::new(RefCell::new(proposal))], cx);
            let marks = [1, 2].map(|row| BreakpointMark {
                row,
                breakpoint: Some(BreakpointState::Enabled),
                frame: Some(FrameArrow::Current),
                target: None,
            });
            let version = view.model().snapshot().version();
            view.set_breakpoints(version, marks.to_vec(), cx);
        });
        draw(cx);
        let (cuts, theme) = view.read_with(cx, |view, _| {
            let drawn = view.drawn_gutter().expect("drawn");
            let cuts: Vec<_> = (drawn.breakpoints.iter())
                .filter(|drawn| drawn.glyph == BreakpointGlyph::CurrentArrow)
                .map(|drawn| (drawn.row, drawn.cut))
                .collect();
            (cuts, view.theme().clone())
        });
        let banded = theme.background.blend(theme.diff_removed_row);
        assert_ne!(banded, theme.background);
        assert_eq!(
            cuts,
            [(1, Some(theme.background)), (2, Some(banded))],
            "assertion: the cut on the banded row is the band over the ground"
        );
    }
}
