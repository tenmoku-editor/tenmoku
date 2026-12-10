//! Other people's cursors a host gives an editor
//! ([`EditorView::set_peer_cursors`]), as live pairing shows them: each
//! peer's selections and carets in its colour, and a flag with its name
//! over its primary caret ([`crate::element::peer_cursors`] draws them).
//!
//! - **Version.** Cursors for a version the buffer doesn't have, or has
//!   forgotten, are ignored, as [`EditorView::set_inlay_hints`] ignores
//!   hints. Their offsets follow edits, local, another pane's and peers'
//!   alike, as hints do ([`crate::inlay_hints::follow`]), until the next
//!   set; a selection with an end an edit deleted the text strictly around
//!   goes until then.
//! - **Flag.** A peer's flag shows for [`FLAG_SHOWS`] after its cursor
//!   moves (a head differing from the one the last set for its id gave, or
//!   its first set) and while the pointer is over its caret or flag.

use std::time::{Duration, Instant};

use fe_buffer::{BufferSnapshot, Version};
use gpui::{Context, Hsla, SharedString, Task};

use crate::EditorView;

/// Another person's cursor in the buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct PeerCursor {
    /// Who it is, kept from set to set.
    pub id: u64,
    /// The name its flag shows.
    pub name: SharedString,
    pub color: Hsla,
    /// Anchor and head byte offsets at `version`, primary first.
    pub selections: Vec<(usize, usize)>,
}

/// How long a peer's flag shows after its cursor moves.
pub const FLAG_SHOWS: Duration = Duration::from_secs(3);

/// A view's peers, their offsets in the buffer at `synced`.
#[derive(Default)]
pub(crate) struct PeerCursors {
    synced: Option<Version>,
    pub(crate) peers: Vec<Peer>,
    /// The peer whose caret or flag the pointer is over.
    pub(crate) hovered: Option<u64>,
}

/// A peer and its flag's state.
pub(crate) struct Peer {
    pub(crate) cursor: PeerCursor,
    /// Its heads as the last set gave them, which a move is told from: not
    /// as edits since have carried them, as typing at a head does.
    reported: Vec<usize>,
    /// When its cursor last moved, on the background executor's clock.
    moved_at: Instant,
    /// Redraws the view as its flag's time is up.
    _hide: Task<()>,
    /// Its flag's fade: whether it's on its way in, and the tween.
    pub(crate) fade: Option<(bool, fe_ui::Tween)>,
}

impl Peer {
    /// Whether its flag is to show at `now`, its caret hovered or not.
    pub(crate) fn flag_shows(&self, now: Instant, hovered: bool) -> bool {
        hovered || now.saturating_duration_since(self.moved_at) < FLAG_SHOWS
    }
}

impl PeerCursors {
    /// Moves the peers' offsets on to `snapshot`'s version, dropping the
    /// selections an edit took an end of.
    fn advance(&mut self, snapshot: &BufferSnapshot) {
        let Some(from) = self.synced else { return };
        if from == snapshot.version() {
            return;
        }
        for peer in &mut self.peers {
            peer.cursor.selections = follow(snapshot, from, &peer.cursor.selections);
        }
        self.synced = Some(snapshot.version());
    }
}

/// `selections`, anchor and head in the buffer at `from`, where they are
/// in `snapshot`, less those with an end an edit took.
fn follow(
    snapshot: &BufferSnapshot,
    from: Version,
    selections: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let ends: Vec<usize> = (selections.iter())
        .flat_map(|&(anchor, head)| [anchor, head])
        .collect();
    let moved = crate::inlay_hints::follow(snapshot, from, &ends);
    (moved.chunks(2))
        .filter_map(|pair| Some((pair[0]?, pair[1]?)))
        .collect()
}

impl EditorView {
    /// Shows `cursors`, whose offsets are in the buffer at `version`, in
    /// place of any shown before, from the next frame: see
    /// [`crate::view::peer_cursors`]. Cursors for a version the buffer
    /// never had, or has forgotten, are ignored.
    pub fn set_peer_cursors(
        &mut self,
        version: Version,
        cursors: Vec<PeerCursor>,
        cx: &mut Context<Self>,
    ) {
        self.model.sync_display();
        let snapshot = self.model.snapshot().clone();
        if version > snapshot.version() || version < snapshot.oldest_version() {
            log::debug!("peer cursors for a version the buffer doesn't have aren't shown");
            return;
        }
        self.sync_peer_cursors();
        let now = cx.background_executor().now();
        let mut old = std::mem::take(&mut self.peer_cursors.peers);
        let mut peers = Vec::with_capacity(cursors.len());
        for mut cursor in cursors {
            let reported: Vec<usize> = (cursor.selections.iter()).map(|&(_, head)| head).collect();
            // Where they are now, clipped to the text.
            let selections = follow(&snapshot, version, &cursor.selections);
            cursor.selections = (selections.into_iter())
                .map(|(anchor, head)| {
                    let clip = |offset| snapshot.resolve(&snapshot.anchor_before(offset));
                    (clip(anchor), clip(head))
                })
                .collect();
            let kept = (old.iter())
                .position(|peer| peer.cursor.id == cursor.id)
                .map(|ix| old.swap_remove(ix));
            let peer = match kept {
                Some(peer) if peer.reported == reported => Peer { cursor, ..peer },
                kept => Peer {
                    cursor,
                    reported,
                    moved_at: now,
                    _hide: cx.spawn(async move |view, cx| {
                        cx.background_executor().timer(FLAG_SHOWS).await;
                        view.update(cx, |_, cx| cx.notify()).ok();
                    }),
                    fade: kept.and_then(|peer| peer.fade),
                },
            };
            peers.push(peer);
        }
        let hovered =
            (self.peer_cursors.hovered).filter(|&id| peers.iter().any(|peer| peer.cursor.id == id));
        self.peer_cursors = PeerCursors {
            synced: Some(snapshot.version()),
            peers,
            hovered,
        };
        cx.notify();
    }

    /// Shows no other people's cursors.
    pub fn clear_peer_cursors(&mut self, cx: &mut Context<Self>) {
        self.peer_cursors = PeerCursors::default();
        cx.notify();
    }

    /// The peers' cursors, at their offsets in the buffer now.
    pub fn peer_cursors(&self) -> Vec<PeerCursor> {
        let Some(from) = self.peer_cursors.synced else {
            return Vec::new();
        };
        let snapshot = self.model.snapshot();
        (self.peer_cursors.peers.iter())
            .map(|peer| PeerCursor {
                selections: follow(snapshot, from, &peer.cursor.selections),
                ..peer.cursor.clone()
            })
            .collect()
    }

    /// Moves the peers' cursors to the buffer as it is, before a frame is
    /// laid out.
    pub(crate) fn sync_peer_cursors(&mut self) {
        if self.peer_cursors.synced.is_none() {
            return;
        }
        let snapshot = self.model.snapshot().clone();
        self.peer_cursors.advance(&snapshot);
    }

    /// Notes the peer whose caret or flag the pointer is over, redrawing
    /// if that changed.
    pub(crate) fn hover_peer_cursor(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if self.peer_cursors.hovered != id {
            self.peer_cursors.hovered = id;
            cx.notify();
        }
    }
}
