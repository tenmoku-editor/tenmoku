//! [`Replica`]: one participant's view of a shared document, as ot.js's
//! client keeps it: synchronized, awaiting confirmation of changes it sent,
//! or awaiting with more changes buffered behind them.

use fe_buffer::{Bias, undo_store::text_hash};
use fe_text::Text;

use crate::{ChangeSet, transform_seq};

/// Changes for the authority: made one after another against revision
/// `base` of its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Send {
    pub base: u64,
    pub changes: Vec<ChangeSet>,
}

/// A participant's state for one document: the authority's revision its
/// text is built on, and its own changes the authority hasn't applied yet.
/// The participant's text is the authority's text at `rev` with the
/// in-flight and then the buffered changes applied.
#[derive(Clone, Debug, Default)]
pub struct Replica {
    rev: u64,
    /// Changes sent and not yet acknowledged.
    in_flight: Vec<ChangeSet>,
    /// Changes made while others were in flight, to send once they're
    /// acknowledged. Empty while nothing is in flight.
    buffered: Vec<ChangeSet>,
}

impl Replica {
    /// A replica whose text is the authority's at `rev`.
    pub fn new(rev: u64) -> Self {
        Self {
            rev,
            ..Self::default()
        }
    }

    /// The authority's revision this replica's text is built on.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Whether the text is the authority's at [`rev`](Self::rev): nothing
    /// is in flight or buffered.
    pub fn is_synchronized(&self) -> bool {
        self.in_flight.is_empty()
    }

    /// Records `change`, just made to the text here. Returns what to send if
    /// nothing is in flight; otherwise it waits behind what is.
    pub fn local(&mut self, change: ChangeSet) -> Option<Send> {
        if change.is_empty() {
            return None;
        }
        if self.in_flight.is_empty() {
            self.in_flight.push(change);
            return Some(self.send());
        }
        self.buffered.push(change);
        None
    }

    /// The authority applied the changes in flight, the last of them as
    /// revision `rev`. Returns the buffered changes, now in flight, to send.
    pub fn ack(&mut self, rev: u64) -> Option<Send> {
        debug_assert!(
            !self.in_flight.is_empty(),
            "nothing in flight to acknowledge"
        );
        self.rev = rev;
        self.in_flight = std::mem::take(&mut self.buffered);
        (!self.in_flight.is_empty()).then(|| self.send())
    }

    /// Takes another participant's `change`, which the authority applied as
    /// revision `rev`, before anything in flight here. Returns it transformed
    /// past the in-flight and buffered changes, theirs first, ready to apply
    /// to the text here; those changes move past it in turn.
    pub fn remote(&mut self, rev: u64, change: &ChangeSet) -> ChangeSet {
        debug_assert_eq!(rev, self.rev + 1, "remote changes arrive in order");
        self.rev = rev;
        let (change, in_flight) = transform_seq(change, &self.in_flight);
        let (change, buffered) = transform_seq(&change, &self.buffered);
        self.in_flight = in_flight;
        self.buffered = buffered;
        change
    }

    /// Where `offset` in the authority's text at [`rev`](Self::rev), such as
    /// another participant's cursor, is in the text here.
    pub fn map_remote_offset(&self, offset: usize, bias: Bias) -> usize {
        (self.in_flight.iter())
            .chain(&self.buffered)
            .fold(offset, |offset, change| change.map_offset(offset, bias))
    }

    /// Whether `local`, the text here, matches `hash`, an authority's
    /// [`Applied::check`](crate::Applied::check) for revision `rev`. Only a
    /// synchronized replica at `rev` can tell; any other answers `true`.
    pub fn check(&self, local: &Text, rev: u64, hash: u64) -> bool {
        !(self.is_synchronized() && self.rev == rev) || text_hash(local) == hash
    }

    fn send(&self) -> Send {
        Send {
            base: self.rev,
            changes: self.in_flight.clone(),
        }
    }
}
