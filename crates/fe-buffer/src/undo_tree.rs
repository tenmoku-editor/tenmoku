//! Each origin's undo history as a tree, as nvim keeps it
//! (`:help undo-branches`).
//!
//! An origin's transactions are the tree's nodes, numbered from 1 in the
//! order they were made ([`UndoNode::seq`], nvim's change numbers, never
//! reused). State 0 is the root, before the origin's first change kept; the
//! state a node leaves is named by its number. A change made after undoing
//! is a new child of the state undone to, so the redos it would once have
//! discarded stay as an abandoned branch.
//!
//! The current branch is the path from the root to the current state (the
//! transactions applied) and the redo chain beyond it: what
//! [`Buffer::undo`](crate::Buffer::undo) and
//! [`Buffer::redo`](crate::Buffer::redo) walk, as they always have. Other
//! origins' transactions interleave with these as before; walking one
//! origin's tree undoes and redoes only its own, under the same conflict
//! rules.

use crate::{Origin, TransactionId};

/// One transaction in an origin's [`UndoTree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoNode {
    /// Its change number, from 1 in the order made.
    pub seq: u64,
    /// The state it was made from: its parent's `seq`, 0 for the root.
    pub parent: u64,
    pub transaction: TransactionId,
    /// When it was made, in milliseconds since the Unix epoch, by
    /// [`Buffer::set_clock`](crate::Buffer::set_clock)'s clock.
    pub at_unix_ms: u64,
    /// Text bytes its batches insert, applied forward.
    pub inserted: usize,
    /// Text bytes its batches remove, applied forward.
    pub removed: usize,
    /// The [`HistoryWrite::number`](crate::HistoryWrite::number)s of the
    /// saves made at the state it leaves, oldest first, on any branch. A
    /// save made while the text was no state of the tree (see `with`) is
    /// on no node, nor the root.
    pub saves: Vec<u64>,
    /// Other nodes that were applied, off the path to `parent`, when it
    /// was made: its state is its parent's with these and itself applied.
    /// Empty but in one case: a transaction started before newer changes
    /// of its origin and set aside
    /// ([`Buffer::with_transaction_aside`](crate::Buffer::with_transaction_aside))
    /// that first changes something after them stays where it was started
    /// in the history, so undo takes back the newer changes first, as it
    /// always has, which can leave it applied while an ancestor isn't; a
    /// change made then lists it here.
    pub with: Vec<u64>,
}

/// One origin's undo history; see [`Buffer::undo_tree`](crate::Buffer::undo_tree).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoTree {
    /// Its nodes, by `seq`. Every node's parent is 0 or another node.
    pub nodes: Vec<UndoNode>,
    /// The current state: the deepest node whose state is all applied
    /// (its path from the root and its `with` states), or 0. That's the
    /// newest transaction applied, but just after undo took back a node
    /// from under a later one ([`UndoNode::with`]), when the text is no
    /// state's and this is the deepest state it holds.
    pub current: u64,
    /// The last change number made, whether or not its node is still kept.
    pub last: u64,
    /// The node redo reapplies next, if any: a child of the current state,
    /// but in the case [`UndoNode::with`] describes, possibly one that was
    /// applied off its path.
    pub redo: Option<u64>,
    /// The numbers of the saves made at the root state.
    pub root_saves: Vec<u64>,
    /// How many of its nodes the history limit or
    /// [`Buffer::compact_log`](crate::Buffer::compact_log) dropped.
    pub dropped: u64,
}

impl UndoTree {
    /// The node numbered `seq`, if it's kept.
    pub fn node(&self, seq: u64) -> Option<&UndoNode> {
        let ix = self
            .nodes
            .binary_search_by_key(&seq, |node| node.seq)
            .ok()?;
        Some(&self.nodes[ix])
    }

    /// Whether `seq` names a state of the tree: the root or a node.
    pub fn contains(&self, seq: u64) -> bool {
        seq == 0 || self.node(seq).is_some()
    }

    /// The children of the state `seq`, oldest first.
    pub fn children(&self, seq: u64) -> impl Iterator<Item = &UndoNode> {
        self.nodes.iter().filter(move |node| node.parent == seq)
    }

    /// The nodes from the root to `seq`, root side first: the transactions
    /// applied in that state, but for any `with` states ([`UndoTree::state`]
    /// has those too). Empty for the root or a state not kept.
    pub fn path(&self, seq: u64) -> Vec<u64> {
        let mut path = Vec::new();
        let mut at = seq;
        while let Some(node) = self.node(at) {
            path.push(node.seq);
            at = node.parent;
            if path.len() > self.nodes.len() {
                break;
            }
        }
        path.reverse();
        path
    }

    /// Every node applied in the state `seq`: its [`UndoTree::path`] and
    /// their `with` states, by `seq`.
    pub fn state(&self, seq: u64) -> Vec<u64> {
        let mut state = self.path(seq);
        for at in state.clone() {
            if let Some(node) = self.node(at) {
                state.extend(node.with.iter().filter(|&&seq| self.node(seq).is_some()));
            }
        }
        state.sort_unstable();
        state.dedup();
        state
    }
}

/// How [`Buffer::undo_to`](crate::Buffer::undo_to) gets from the current
/// state to another: the nodes it undoes, the last made first, up to the
/// states' common ancestor, then those it redoes, the first made first,
/// down to the target. A walk taking its own steps takes them with
/// [`Buffer::undo_node`](crate::Buffer::undo_node) and
/// [`Buffer::redo_node`](crate::Buffer::redo_node).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoPath {
    pub undo: Vec<u64>,
    pub redo: Vec<u64>,
}

/// A walk [`Buffer::begin_undo_to`](crate::Buffer::begin_undo_to) began:
/// take its [`UndoPath`]'s steps, then hand it to
/// [`Buffer::end_undo_to`](crate::Buffer::end_undo_to), which applies the
/// history limit the walk held off.
#[derive(Debug)]
#[must_use = "end the walk with Buffer::end_undo_to"]
pub struct UndoWalk {
    pub path: UndoPath,
    /// The origin of the open transaction the walk closed, to trim.
    pub(crate) closed: Option<Origin>,
}

/// Why [`Buffer::set_redo_branch`](crate::Buffer::set_redo_branch) refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchError {
    /// The change isn't an undone child of the current state.
    NotAChild(u64),
}

impl std::fmt::Display for BranchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAChild(seq) => f.write_str(&kiln_l10n::tr!(
                "buffer-redo-branch-not-a-child",
                seq = *seq
            )),
        }
    }
}

impl std::error::Error for BranchError {}
