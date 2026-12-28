//! Images under a notebook cell (`notebook.rs`): a matplotlib figure or
//! `display(<PNG bytes>)` in a cell comes back from the kernel as an `image`
//! ([`crate::notebook_kernel::KernelEvent::Image`]) and sits in the cell's
//! output between the text rows around it.
//!
//! - **A block, drawn over.** An image is a [`fe_gpui::HostBlockKind::Reserve`]
//!   block, [`rows`] tall: its pixel height at the editor's scale (a pixel a
//!   logical pixel), scaled down to the text area's width if it's wider,
//!   at most [`MAX_IMAGE_ROWS`]. The text area is what counts, not the
//!   gutter. The pane draws the picture over the block
//!   where the editor's frame laid it out ([`layer`], as `peek.rs` does its
//!   view), clipped to the editor, its aspect ratio kept. The editor's line
//!   height and width reach the blocks through [`Calibration`]: the layer
//!   measures them from a placed block and the hub places the blocks again
//!   when they differ, so the first frame's guess is corrected by the next.
//! - **Decoded defensively.** The PNG's IHDR is read first, with no decoder
//!   involved: an image of more than [`MAX_SIDE`] pixels a side, or that
//!   isn't a PNG, is never decoded and shows `Image could not be shown` as a
//!   text row, as does one GPUI's decoder (on the background executor,
//!   [`decode`]) refuses. fe-gpui's `image_viewer.rs` caps pixels at
//!   100 million, which [`MAX_SIDE`] squared stays under; its limit isn't
//!   exported, so isn't shared. An image over [`MAX_BYTES`], or the
//!   [`MAX_IMAGES`] + 1th of a run, is dropped with a note row.
//! - **Dropped with the output.** The decoded picture lives in the output's
//!   [`OutImage`]: a rerun, Clear Outputs and a closed document drop it, and
//!   a kernel restart too (the block then says so, as text). [`live`] counts
//!   the pictures alive on this thread, for tests; the pixels GPUI keeps in
//!   its atlas are let go by [`release`], which the hub calls as it drops them.
//! - **A click copies it.** The image goes to the clipboard as a PNG: there
//!   is no image tab for bytes (fe-gpui's viewer reads a path), and nothing
//!   is written to disk.

use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use fe_gpui::EditorView;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClipboardItem, ContentMask, Entity, ImageFormat,
    IntoElement, Pixels, Point, RenderImage, Styled as _, SvgRenderer, Task, canvas, img, px,
};

use crate::{
    notebook,
    notebook_kernel::{MAX_IMAGE, MAX_IMAGES},
    pane::Pane,
};

/// The most rows an image block is.
pub(crate) const MAX_IMAGE_ROWS: u32 = 24;

/// The most pixels an image may be on a side: past it, it isn't decoded.
pub(crate) const MAX_SIDE: u32 = 8192;

/// The most bytes of one image kept.
pub(crate) const MAX_BYTES: usize = MAX_IMAGE;

/// The most images kept for one run of a cell.
pub(crate) const MAX_PER_RUN: usize = MAX_IMAGES;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static RETIRED: RefCell<Vec<Arc<RenderImage>>> = const { RefCell::new(Vec::new()) };
}

/// Lets go of the pixels of every picture dropped since the last call, in
/// every window's atlas: the pictures dropped hand them here, and whoever
/// dropped them calls this at once, so none is held past its output.
pub(crate) fn release(cx: &mut App) {
    let old = RETIRED.with(|retired| std::mem::take(&mut *retired.borrow_mut()));
    if old.is_empty() {
        return;
    }
    // Deferred: a caller inside a window's update has that window out of
    // the app's hands, and its atlas is among those to clean.
    cx.defer(move |cx| {
        for image in old {
            for window in cx.windows() {
                let image = image.clone();
                let id = image.id;
                let dropped = window.update(cx, |_, window, _| window.drop_image(image).is_ok());
                #[cfg(test)]
                if dropped.unwrap_or(false) {
                    RELEASED.with(|released| released.borrow_mut().push((id, window.window_id())));
                }
                #[cfg(not(test))]
                let _ = (dropped, id);
            }
        }
    });
}

/// Which windows' atlases each released image was dropped from: its
/// `RenderImage` id and the window.
#[cfg(all(test, unix))]
pub(crate) fn released() -> Vec<(gpui::ImageId, gpui::WindowId)> {
    RELEASED.with(|released| released.borrow().clone())
}

#[cfg(test)]
thread_local! {
    static RELEASED: RefCell<Vec<(gpui::ImageId, gpui::WindowId)>> = const { RefCell::new(Vec::new()) };
}

/// How many dropped pictures wait to be [`release`]d.
#[cfg(all(test, unix))]
pub(crate) fn retired() -> usize {
    RETIRED.with(|retired| retired.borrow().len())
}

/// What the layer last drew, on this thread: each image's block id, the
/// bounds it was drawn in and its clip.
#[cfg(all(test, unix))]
pub(crate) fn drawn() -> Vec<Drawn> {
    DRAWN.with(|drawn| drawn.borrow().clone())
}

/// An image drawn: its block's id, its bounds and the clip.
#[cfg(test)]
pub(crate) type Drawn = (u64, Bounds<Pixels>, Bounds<Pixels>);

#[cfg(test)]
thread_local! {
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
}

/// How many decoded pictures are alive on this thread.
#[cfg(all(test, unix))]
pub(crate) fn live() -> usize {
    LIVE.with(Cell::get)
}

/// A decoded image. Dropping it lets its pixels go: the count goes down, and
/// its pixels wait for [`release`].
pub(crate) struct Picture(Arc<RenderImage>);

impl Picture {
    fn new(image: Arc<RenderImage>) -> Self {
        LIVE.with(|live| live.set(live.get() + 1));
        Self(image)
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        LIVE.with(|live| live.set(live.get().saturating_sub(1)));
        RETIRED.with(|retired| retired.borrow_mut().push(self.0.clone()));
    }
}

/// Why an image shows as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Too big, not a PNG, or one the decoder refused.
    Broken,
    /// Its kernel restarted.
    Restarted,
}

/// What an image is, so far.
pub(crate) enum Look {
    Decoding,
    Ready(Picture),
    Failed(Why),
}

/// An image of a cell's output.
pub(crate) struct OutImage {
    pub(crate) id: u64,
    pub(crate) bytes: Arc<Vec<u8>>,
    /// Its pixel width and height, from the IHDR.
    pub(crate) size: (u32, u32),
    pub(crate) look: Look,
    /// How many of the output's lines came before it.
    pub(crate) at: usize,
    /// The decoding, until it ends: dropped with the image.
    pub(crate) task: Option<Task<()>>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// What an output does with an image the kernel sent.
pub(crate) enum Admitted {
    /// Kept, and to decode: the image's id.
    Decode(u64),
    /// Kept as text, or dropped with a note.
    Shown,
}

/// The pixel size a PNG's IHDR says, if `bytes` begins as a PNG does and
/// its sides aren't zero.
pub(crate) fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let rest = bytes.strip_prefix(SIGNATURE)?;
    let header = rest.get(..16)?;
    if &header[4..8] != b"IHDR" || header[..4] != 13u32.to_be_bytes() {
        return None;
    }
    let side = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("four bytes"));
    let (width, height) = (side(8), side(12));
    (width > 0 && height > 0).then_some((width, height))
}

impl OutImage {
    /// A new image for `bytes`: to decode unless its header refuses it.
    pub(crate) fn new(bytes: Vec<u8>, at: usize) -> Self {
        let size =
            png_size(&bytes).filter(|(width, height)| *width <= MAX_SIDE && *height <= MAX_SIDE);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            size: size.unwrap_or((0, 0)),
            look: match size {
                Some(_) => Look::Decoding,
                None => Look::Failed(Why::Broken),
            },
            bytes: Arc::new(bytes),
            at,
            task: None,
        }
    }

    /// The image decoded, or not.
    pub(crate) fn decoded(&mut self, image: Option<Arc<RenderImage>>) {
        self.task = None;
        self.look = match image {
            Some(image) => Look::Ready(Picture::new(image)),
            None => Look::Failed(Why::Broken),
        };
    }

    /// Lets go of the picture, if it has one: its kernel restarted.
    pub(crate) fn restarted(&mut self) {
        if !matches!(self.look, Look::Failed(_)) {
            self.task = None;
            self.look = Look::Failed(Why::Restarted);
        }
    }
}

/// What the layer needs to measure to size blocks: the editor's line height
/// and the width an image may have, both in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Calibration {
    pub(crate) line_height: f32,
    pub(crate) width: f32,
}

impl Default for Calibration {
    /// Until a frame measures them.
    fn default() -> Self {
        Self {
            line_height: 20.,
            width: 800.,
        }
    }
}

impl Calibration {
    /// Whether `other` differs enough to place the blocks again.
    pub(crate) fn differs(&self, other: &Self) -> bool {
        (self.line_height - other.line_height).abs() > 0.01 || (self.width - other.width).abs() > 1.
    }
}

/// How many rows an image of `size` pixels takes: its height, scaled down if
/// it's wider than `calibration`'s width, in lines, rounded up, at least one
/// and at most [`MAX_IMAGE_ROWS`].
pub(crate) fn rows(size: (u32, u32), calibration: Calibration) -> u32 {
    let (width, height) = (size.0 as f32, size.1 as f32);
    let scale = (calibration.width / width).min(1.);
    let rows = (height * scale / calibration.line_height).ceil();
    (rows as u32).clamp(1, MAX_IMAGE_ROWS)
}

/// `bytes` decoded by GPUI's PNG decoder: for the background executor.
pub(crate) fn decode(bytes: &[u8], svg: SvgRenderer) -> Option<Arc<RenderImage>> {
    gpui::Image::from_bytes(ImageFormat::Png, bytes.to_vec())
        .to_image_data(svg)
        .ok()
}

/// What the pane draws or copies of an image block.
#[derive(Clone)]
pub(crate) struct Shown {
    /// `None` until it's decoded.
    pub(crate) image: Option<Arc<RenderImage>>,
    pub(crate) size: (u32, u32),
    pub(crate) bytes: Arc<Vec<u8>>,
}

impl OutImage {
    pub(crate) fn shown(&self) -> Shown {
        Shown {
            image: match &self.look {
                Look::Ready(picture) => Some(picture.0.clone()),
                _ => None,
            },
            size: self.size,
            bytes: self.bytes.clone(),
        }
    }
}

/// The notebook's image blocks of `editor`, as its last frame placed them:
/// the block, what it shows and the rows it was given. The block's bounds
/// are the editor's text area (the reserved block's, less the gutter at its
/// left) and its clip is cut to the same: an image is sized, drawn and hit
/// against what the code has, never the gutter.
fn placed(editor: &Entity<EditorView>, cx: &App) -> Vec<(fe_gpui::ReservedBlock, Shown, u32)> {
    let view = editor.read(cx);
    // The x the code starts at, in the window: none before a frame.
    let text_left = view.drawn_gutter().map(|gutter| gutter.text_left);
    (view.reserved_blocks().iter())
        .filter(|block| notebook::is_ours(block.id))
        .filter_map(|block| {
            let mut block = *block;
            let left = text_left?.max(block.bounds.left());
            let width = (block.bounds.right() - left).max(px(0.));
            block.bounds = Bounds::new(
                Point::new(left, block.bounds.origin.y),
                gpui::size(width, block.bounds.size.height),
            );
            block.clip = block.clip.intersect(&Bounds::new(
                Point::new(left, block.clip.origin.y),
                gpui::size(width, block.clip.size.height),
            ));
            let rows = (view.blocks().iter())
                .find(|candidate| candidate.id == block.id)?
                .rows;
            let shown = notebook::image(editor.entity_id(), block.id, cx)?;
            Some((block, shown, rows))
        })
        .collect()
}

/// The pane's notebook images drawn over their blocks, while its active
/// editor shows them: prepainted after the editor, where its frame laid
/// them out ([`EditorView::reserved_blocks`]), clipped to the editor, each
/// scaled down to fit its block and no larger than itself.
pub(crate) fn layer(pane: &Pane) -> Option<impl IntoElement + use<>> {
    let editor = pane.active_editor()?.clone();
    let layer = canvas(
        move |_, window, cx| {
            release(cx);
            let blocks = placed(&editor, cx);
            if let Some((block, _, rows)) = blocks.first() {
                let measured = Calibration {
                    line_height: f32::from(block.bounds.size.height) / *rows as f32,
                    width: f32::from(block.bounds.size.width),
                };
                let editor = editor.clone();
                window.defer(cx, move |_, cx| notebook::calibrate(&editor, measured, cx));
            }
            let mut drawn: Vec<(AnyElement, Bounds<Pixels>)> = Vec::new();
            #[cfg(test)]
            DRAWN.with(|drawn| drawn.borrow_mut().clear());
            for (block, shown, _) in blocks {
                let Some(image) = shown.image else {
                    continue;
                };
                let (width, height) = (shown.size.0 as f32, shown.size.1 as f32);
                let bounds = block.bounds;
                let fit = (f32::from(bounds.size.width) / width)
                    .min(f32::from(bounds.size.height) / height)
                    .min(1.);
                let mut element: AnyElement = img(image)
                    .w(px(width * fit))
                    .h(px(height * fit))
                    .into_any_element();
                let space = gpui::size(
                    AvailableSpace::Definite(px(width * fit)),
                    AvailableSpace::Definite(px(height * fit)),
                );
                window.with_content_mask(Some(ContentMask { bounds: block.clip }), |window| {
                    element.prepaint_as_root(bounds.origin, space, window, cx);
                });
                #[cfg(test)]
                DRAWN.with(|drawn| {
                    let size = gpui::size(px(width * fit), px(height * fit));
                    let at = Bounds::new(bounds.origin, size);
                    drawn.borrow_mut().push((block.id, at, block.clip));
                });
                drawn.push((element, block.clip));
            }
            drawn
        },
        |_, drawn, window, cx| {
            for (mut element, clip) in drawn {
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    element.paint(window, cx);
                });
            }
        },
    );
    Some(layer.absolute().top_0().left_0().size_full())
}

/// A press at `position` over an image of `editor`'s: the image is copied
/// to the clipboard as a PNG, and true. False elsewhere.
pub(crate) fn copy(editor: &Entity<EditorView>, position: Point<Pixels>, cx: &mut App) -> bool {
    let hit = placed(editor, cx).into_iter().find(|(block, shown, _)| {
        let (width, height) = (shown.size.0 as f32, shown.size.1 as f32);
        let fit = (f32::from(block.bounds.size.width) / width)
            .min(f32::from(block.bounds.size.height) / height)
            .min(1.);
        let drawn = Bounds::new(
            block.bounds.origin,
            gpui::size(px(width * fit), px(height * fit)),
        );
        drawn.contains(&position) && block.clip.contains(&position)
    });
    let Some((_, shown, _)) = hit else {
        return false;
    };
    let image = gpui::Image::from_bytes(ImageFormat::Png, shown.bytes.to_vec());
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
    true
}
