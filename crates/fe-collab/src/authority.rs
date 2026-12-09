//! [`Authority`]: the host's copy of one shared document, which puts every
//! participant's changes in one order.

use std::collections::{VecDeque, vec_deque};

use fe_buffer::{Bias, undo_store::text_hash};
use fe_text::Text;

use crate::{ChangeSet, transform};

/// How often an [`Applied`] carries a hash of the text: every this many
/// revisions.
pub const CHECK_EVERY: u64 = 64;

/// The revisions an authority keeps by default, for changes made against
/// older ones.
pub const MAX_REVISIONS: usize = 1_000;

/// The bytes of changes an authority keeps by default ([`MAX_REVISIONS`]
/// applies too, whichever is reached first).
pub const MAX_BYTES: usize = 4 << 20;

/// One changeset the authority applied, as the other participants get it,
/// and as an acknowledgement to the one who sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    /// The revision this change made.
    pub rev: u64,
    /// The change, in the coordinates of the text at `rev - 1`.
    pub changes: ChangeSet,
    /// Every [`CHECK_EVERY`]th revision, the
    /// [`text_hash`](fe_buffer::undo_store::text_hash) of the text at `rev`,
    /// so a replica can tell it has drifted.
    pub check: Option<u64>,
}

/// Why the authority refused changes; nothing of them was applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Their base revision is older than the history the authority keeps, or
    /// newer than its own. The sender has to catch up from the whole text.
    Stale,
    /// A change doesn't fit the text at its base: a range past its end or
    /// off a char boundary.
    Invalid,
}

/// The host's copy of one document: its text, its revision, and the changes
/// that made the latest revisions, to transform changes made against them.
pub struct Authority {
    text: Text,
    rev: u64,
    /// The changes that made revisions `rev - history.len() + 1 ..= rev`.
    history: VecDeque<ChangeSet>,
    history_bytes: usize,
    max_revisions: usize,
    max_bytes: usize,
}

impl Authority {
    /// The document as it stands, at revision 0.
    pub fn new(text: Text) -> Self {
        Self {
            text,
            rev: 0,
            history: VecDeque::new(),
            history_bytes: 0,
            max_revisions: MAX_REVISIONS,
            max_bytes: MAX_BYTES,
        }
    }

    /// Keeps at most `max_revisions` changes, and `max_bytes` of them, in
    /// place of [`MAX_REVISIONS`] and [`MAX_BYTES`].
    pub fn with_limits(mut self, max_revisions: usize, max_bytes: usize) -> Self {
        self.max_revisions = max_revisions;
        self.max_bytes = max_bytes;
        self.trim();
        self
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Applies `changes`, made one after another against revision `base`,
    /// each taking the next revision. Each is transformed past the changes
    /// applied since `base`, theirs first. All apply, or none does.
    pub fn receive(&mut self, base: u64, changes: Vec<ChangeSet>) -> Result<Vec<Applied>, Refused> {
        let mut concurrent: Vec<ChangeSet> =
            self.since(base).ok_or(Refused::Stale)?.cloned().collect();
        // The length of the text at `base`, back through the changes since,
        // and then after each change here.
        let mut len = (concurrent.iter().rev()).fold(self.text.len(), |len, theirs| {
            len + theirs.deleted_len() - theirs.inserted_len()
        });
        let mut text = self.text.clone();
        let mut made = Vec::with_capacity(changes.len());
        for mut change in changes {
            // Checked against the text it was made for, so transforming it,
            // whose offsets stay within that text's and what's inserted, can't
            // overflow.
            if !change.within(len) {
                return Err(Refused::Invalid);
            }
            len = change.len_after(len);
            for theirs in &mut concurrent {
                let (theirs_after, change_after) = transform(theirs, &change);
                *theirs = theirs_after;
                change = change_after;
            }
            // An offset moves only by whole inserted strings, or to the ends
            // of a range the other side replaced, so one off a char boundary
            // of its text is off one here, or on an edge of an edit.
            if !change.fits(&text) {
                return Err(Refused::Invalid);
            }
            text = change.apply(&text);
            made.push((change, text.clone()));
        }
        let applied = (made.into_iter())
            .map(|(changes, text)| {
                self.rev += 1;
                self.history_bytes += changes.weight();
                self.history.push_back(changes.clone());
                Applied {
                    rev: self.rev,
                    changes,
                    check: self
                        .rev
                        .is_multiple_of(CHECK_EVERY)
                        .then(|| text_hash(&text)),
                }
            })
            .collect();
        self.text = text;
        self.trim();
        Ok(applied)
    }

    /// The changes that made each revision after `rev`, to catch a
    /// participant up from it, or `None` if `rev` is older than the history
    /// or newer than the authority.
    pub fn changes_since(&self, rev: u64) -> Option<Vec<(u64, ChangeSet)>> {
        let since = self.since(rev)?;
        Some((rev + 1..).zip(since.cloned()).collect())
    }

    /// Where `offset` in the text at revision `rev` is now, as
    /// [`ChangeSet::map_offset`] moves it through each change since, or
    /// `None` if `rev` is outside the history.
    pub fn map_offset_since(&self, rev: u64, offset: usize, bias: Bias) -> Option<usize> {
        let since = self.since(rev)?;
        Some(since.fold(offset, |offset, change| change.map_offset(offset, bias)))
    }

    /// The changes after `rev`, if the history reaches back to it.
    fn since(&self, rev: u64) -> Option<vec_deque::Iter<'_, ChangeSet>> {
        let back = usize::try_from(self.rev.checked_sub(rev)?).ok()?;
        let len = self.history.len();
        (back <= len).then(|| self.history.range(len - back..))
    }

    fn trim(&mut self) {
        while self.history.len() > self.max_revisions || self.history_bytes > self.max_bytes {
            let Some(oldest) = self.history.pop_front() else {
                break;
            };
            self.history_bytes -= oldest.weight();
        }
    }
}
