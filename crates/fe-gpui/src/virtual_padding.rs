//! Virtual padding a host gives an editor
//! ([`EditorView::set_virtual_padding`]): blank space some em-columns wide
//! at buffer offsets, such as a table mode lining up a CSV file's columns.
//!
//! - **Room.** Each padding is laid out as an inlay hint's text is
//!   ([`crate::inlay_hints`]), as spaces in the editor font, one per
//!   column, and paints nothing: the text after it shifts right, the caret
//!   is never inside it (a click in it lands at its offset, each caret a
//!   click leaves there drawn at whichever edge is nearer the click, until
//!   it moves, a key or command comes, or a composition starts), and copy, find and save see
//!   only the text.
//! - **Edits.** Padding follows edits as hints do until the next set; one
//!   whose offset an edit deleted text strictly around goes.
//! - Padding, hints and colour swatches are set apart: setting one never
//!   replaces the others. At one offset they show in the order hint,
//!   swatch, padding.

use fe_buffer::Version;
use fe_display::layout;
use gpui::{Bounds, Hsla, Pixels, Point};

use crate::EditorView;

/// A view's padding, `(offset, columns)` in order, with the offsets in the
/// buffer at `synced`.
#[derive(Default)]
pub(crate) struct Padding {
    synced: Option<Version>,
    padding: Vec<(usize, u32)>,
    /// Carets a press left at padding, `(offset, edge)` in order, in the
    /// buffer at `edges_at`: each is drawn at that edge of the padding
    /// while it stays there.
    edges: Vec<(usize, Edge)>,
    edges_at: Option<Version>,
    /// The bar carets the last frame drew ([`EditorView::drawn_bar_carets`]).
    pub(crate) drawn: Vec<Bounds<Pixels>>,
}

/// Which edge of padding a caret at its offset is drawn at: the left, just
/// past the hints and swatches there, or the right, just before the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Left,
    Right,
}

impl Padding {
    /// The columns of padding at `offset`, if any.
    fn columns_at(&self, offset: usize) -> Option<u32> {
        let first = self.padding.partition_point(|&(at, _)| at < offset);
        let columns: u32 = (self.padding[first..].iter())
            .take_while(|&&(at, _)| at == offset)
            .map(|&(_, columns)| columns)
            .sum();
        (columns > 0).then_some(columns)
    }
}

impl Padding {
    /// Moves the padding on to `snapshot`'s version, dropping any an edit
    /// took the text around.
    fn advance(&mut self, snapshot: &fe_buffer::BufferSnapshot) {
        let Some(from) = self.synced else { return };
        if from == snapshot.version() {
            return;
        }
        let offsets: Vec<usize> = self.padding.iter().map(|&(offset, _)| offset).collect();
        let mut moved = crate::inlay_hints::follow(snapshot, from, &offsets).into_iter();
        self.padding
            .retain_mut(|(offset, _)| match moved.next().flatten() {
                Some(to) => {
                    *offset = to;
                    true
                }
                None => false,
            });
        self.synced = Some(snapshot.version());
    }
}

impl EditorView {
    /// Shows `padding`, each `(offset, columns)` blank space `columns`
    /// em-columns wide at its offset in the buffer at `version`, in place of
    /// any shown before, from the next frame: see [`crate::virtual_padding`].
    /// Padding for a version the buffer never had, or has forgotten, is
    /// ignored, as [`EditorView::set_inlay_hints`] ignores hints.
    pub fn set_virtual_padding(&mut self, version: Version, mut padding: Vec<(usize, u32)>) {
        self.model.sync_display();
        let snapshot = self.model.snapshot();
        if version > snapshot.version() || version < snapshot.oldest_version() {
            log::warn!("virtual padding for a version the buffer doesn't have isn't shown");
            return;
        }
        padding.retain(|&(_, columns)| columns > 0);
        // Clipped, in order, so a frame lays them out in order.
        if version == snapshot.version() {
            for (offset, _) in &mut padding {
                *offset = snapshot.resolve(&snapshot.anchor_before(*offset));
            }
        }
        padding.sort_by_key(|&(offset, _)| offset);
        self.virtual_padding = Padding {
            synced: Some(version),
            padding,
            ..Padding::default()
        };
        let snapshot = snapshot.clone();
        self.virtual_padding.advance(&snapshot);
    }

    /// Shows no padding.
    pub fn clear_virtual_padding(&mut self) {
        self.virtual_padding = Padding::default();
    }

    /// The padding shown, `(offset, columns)` with each offset in the buffer
    /// now.
    pub fn virtual_padding(&self) -> Vec<(usize, u32)> {
        let padding = &self.virtual_padding;
        let Some(from) = padding.synced else {
            return Vec::new();
        };
        let offsets: Vec<usize> = padding.padding.iter().map(|&(offset, _)| offset).collect();
        (crate::inlay_hints::follow(self.model.snapshot(), from, &offsets).into_iter())
            .zip(&padding.padding)
            .filter_map(|(offset, &(_, columns))| Some((offset?, columns)))
            .collect()
    }

    /// After a press, or a drag, at `position`: if it left a caret at
    /// padding, pressed within the padding or just past it, the edge nearer
    /// the press is where that caret is drawn ([`EditorView::padding_edges`])
    /// until it moves, a key or command comes, or the text changes. The
    /// other carets keep theirs.
    pub(crate) fn note_padding_edge(&mut self, position: Point<Pixels>) {
        let version = self.model.snapshot().version();
        let carets = self.caret_heads();
        let padding = &mut self.virtual_padding;
        if padding.edges_at != Some(version) {
            padding.edges.clear();
        }
        padding.edges_at = Some(version);
        padding
            .edges
            .retain(|(at, _)| carets.binary_search(at).is_ok());
        let text = self.model.text();
        let Some(layout) = (self.layout.as_mut()).filter(|layout| layout.version == version) else {
            return;
        };
        let pressed = layout.offset_at(text, position);
        if carets.binary_search(&pressed).is_err() {
            return;
        }
        padding.edges.retain(|&(at, _)| at != pressed);
        let Some(columns) = padding.columns_at(pressed) else {
            return;
        };
        if let Some(edge) = layout.padding_edge_at(pressed, columns, position) {
            let ix = padding.edges.partition_point(|&(at, _)| at < pressed);
            padding.edges.insert(ix, (pressed, edge));
        }
    }

    /// The heads of the empty selections, in order.
    fn caret_heads(&self) -> Vec<usize> {
        (self.model.selections().into_iter())
            .filter(|selection| selection.range.is_empty())
            .map(|selection| selection.head())
            .collect()
    }

    /// Forgets where presses left carets at padding: a key or a command
    /// came, which may move them, however soon they come back.
    pub(crate) fn forget_padding_edges(&mut self) {
        self.virtual_padding.edges.clear();
    }

    /// The carets a press left at an edge of padding, with the columns
    /// there, while the text is as it was, each caret is still there and
    /// nothing is composing: `(offset, columns, edge)`, in order.
    pub(crate) fn padding_edges(&self) -> Vec<(usize, u32, Edge)> {
        let padding = &self.virtual_padding;
        if padding.edges.is_empty()
            || padding.edges_at != Some(self.model.snapshot().version())
            || self.composition().is_some()
        {
            return Vec::new();
        }
        let carets = self.caret_heads();
        (padding.edges.iter())
            .filter(|(at, _)| carets.binary_search(at).is_ok())
            .filter_map(|&(at, edge)| Some((at, padding.columns_at(at)?, edge)))
            .collect()
    }

    /// After a frame: keeps only the edges still drawn, so a caret that
    /// left is drawn at its offset if it comes back.
    pub(crate) fn forget_moved_padding_edges(&mut self) {
        let kept = self.padding_edges();
        let padding = &mut self.virtual_padding;
        padding
            .edges
            .retain(|(at, _)| kept.iter().any(|(kept, ..)| kept == at));
    }

    /// The bar carets the last frame drew, in window coordinates, at an
    /// edge of padding where a press left them there.
    #[doc(hidden)]
    pub fn drawn_bar_carets(&self) -> &[Bounds<Pixels>] {
        &self.virtual_padding.drawn
    }

    /// Moves the padding to the buffer as it is, before a frame is laid out.
    pub(crate) fn sync_virtual_padding(&mut self) {
        if self.virtual_padding.synced.is_none() {
            return;
        }
        let snapshot = self.model.snapshot().clone();
        self.virtual_padding.advance(&snapshot);
    }
}

/// The padding a frame lays out, after the view's hints and swatches: a
/// space in the editor font for each column, in the transparent style.
pub(crate) fn inlays(view: &EditorView) -> impl Iterator<Item = layout::Inlay<Hsla>> + '_ {
    (view.virtual_padding.padding.iter()).map(|&(offset, columns)| layout::Inlay {
        offset,
        text: " ".repeat(columns as usize),
        style: Hsla::transparent_black(),
    })
}

/// The padding in the buffer range `range`, its ends included:
/// `(offset, columns)`, in order.
pub(crate) fn within(view: &EditorView, range: std::ops::Range<usize>) -> &[(usize, u32)] {
    let padding = &view.virtual_padding.padding;
    let first = padding.partition_point(|&(offset, _)| offset < range.start);
    let end = padding.partition_point(|&(offset, _)| offset <= range.end);
    &padding[first..end.max(first)]
}

/// The padding in the buffer range `range`: `(offset - range.start, the
/// padding's spaces)`, in order, for a row laid out on its own, such as a
/// pinned header's ([`crate::element::sticky_scroll`]).
pub(crate) fn in_range(view: &EditorView, range: std::ops::Range<usize>) -> Vec<(usize, String)> {
    let start = range.start;
    (within(view, range).iter())
        .map(|&(offset, columns)| (offset - start, " ".repeat(columns as usize)))
        .collect()
}
