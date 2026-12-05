//! A headless AI changeset: the proposals one chat turn made for several
//! files, reviewed together. Per-file and per-hunk accept and reject, accept
//! all, reject all, a summary, and a checkpoint that reverts everything the
//! turn accepted.
//!
//! A [`Changeset`] owns no buffers and no GPUI. It holds the same
//! `Rc<RefCell<ProposedChange>>` the editor view and `ScriptedAi` hold, and
//! borrows buffers per call through a [`BufferSet`] the workbench implements.
//!
//! Accepting goes through [`ProposedChange::accept_as`] with [`Origin::User`],
//! so each accept is a user-origin transaction, as the proposal API defines.
//!
//! # Counts
//!
//! [`Changeset::add_file`] records the proposal's hunk counts as it stands
//! (every hunk pending unless it was already decided). They are read again
//! from the buffer whenever it is reachable (a listing, summary or any
//! decision) and kept for when it is not.
//!
//! # Checkpoint
//!
//! The first accept in a file that applies something records its pre-accept
//! text and version, then the version after every accept and the
//! [`TransactionId`]s. `fe-buffer` has no undo-by-id primitive:
//! [`Buffer::undo`] takes the newest transaction matching an origin filter,
//! which cannot tell this changeset's accepts from the user's other
//! transactions. So revert uses the version check and a text restore only:
//! [`Changeset::revert`] replaces the file's text with the pre-accept text as
//! one new transaction (`reapplied: true`) when the buffer's version is the
//! one after the last accept and nothing edited between accepts. A file
//! edited since is never overwritten by it; it reports
//! [`RevertOutcome::NeedsConfirm`], and [`Changeset::revert_forced`]
//! restores the text anyway. The recorded transaction ids stay in the
//! checkpoint for a host that gains undo-by-id.
//!
//! After a revert the shared proposal is rebuilt over the restored text,
//! from the hunks as they stood at the first accept, keeping no-op ones
//! (insertions that user edits had merged into one point become one
//! insertion). Its hunk ids are new, and every hunk, stale or rejected
//! earlier, is pending again.
//!
//! # New and deleted files
//!
//! A file the turn creates ([`Changeset::add_new_file`]) or deletes
//! ([`Changeset::add_deleted_file`]) is one hunk, decided whole, and carries
//! a precondition (`docs/designs/agent-lanes.md` § New and deleted files),
//! checked against the file as [`BufferSet::file_now`] finds it each time
//! the changeset is listed and again at accept: a new file's path must not
//! exist (add/add), a deletion's file must still hold the text it was made
//! against (delete/modify). One broken is stale for good: it can only be
//! rejected. A deletion of a file the user deleted already is accepted
//! changing nothing. Reverting an accepted deletion makes the file again as
//! an unsaved buffer ([`BufferSet::create`]).

use std::{
    cell::RefCell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fe_buffer::{
    Buffer, BufferId, BufferSnapshot, DetachedMismatch, HunkId, HunkStatus, HunkView, Origin,
    ProposalError, ProposedChange, RestoredHunk, TransactionId, Version,
};
use kiln_l10n::tr;

use crate::lane_project::{FilePrecondition, Placement, PreconditionCheck};

/// The buffers a changeset reaches, by id. The workbench implements this;
/// tests implement it over a map.
pub trait BufferSet {
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut Buffer>;

    /// Creates a buffer holding `text` for a new file. `None` if it can't.
    fn create(&mut self, _path: &Path, _text: &str) -> Option<BufferId> {
        None
    }

    /// Removes a buffer made by [`BufferSet::create`]. Whether it was there.
    fn remove(&mut self, _id: BufferId) -> bool {
        false
    }

    /// The one buffer every user of the existing file `path` shares: the
    /// one held for it, else the file read from disk into a buffer of its
    /// own. `None` if it can't be read.
    fn load(&mut self, _path: &Path) -> Option<BufferId> {
        None
    }

    /// The buffer held for the existing file `path`, if one is, without
    /// reading the file.
    fn held(&mut self, _path: &Path) -> Option<BufferId> {
        None
    }

    /// The file `path` as the user has it now, for a new file's or a
    /// deletion's precondition: its buffer's text if one holds it, else the
    /// disk's. A set that can't tell finds every path absent.
    fn file_now(&mut self, _path: &Path) -> FileNow {
        FileNow::Absent
    }

    /// Deletes the user's file `path`, accepting a deletion whose
    /// precondition holds. Whether it went.
    fn delete(&mut self, _path: &Path) -> bool {
        false
    }
}

/// A file as a whole-file change's precondition finds it now
/// (`docs/designs/agent-lanes.md` § New and deleted files).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileNow {
    /// Neither on disk nor as a buffer.
    Absent,
    /// Its text: its buffer's, else the disk's.
    Text(String),
    /// There, or perhaps there, but not readable as text: no precondition
    /// holds against it.
    Unknown,
}

impl FileNow {
    /// What `precondition` finds of the file: an unknown one breaks every
    /// precondition.
    pub fn check(&self, precondition: &FilePrecondition) -> PreconditionCheck {
        match self {
            FileNow::Absent => precondition.check(None),
            FileNow::Text(text) => precondition.check(Some(text)),
            FileNow::Unknown => PreconditionCheck::Stale,
        }
    }
}

/// Why a hunk or file could not be decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesetError {
    /// The file's buffer is gone, or its text moved so a hunk no longer
    /// applies. Nothing was applied to the file.
    Conflict { path: PathBuf },
    /// The changeset has no such file.
    NoSuchFile { path: PathBuf },
    /// The hunk is not pending, or is not in that file (or the file is a new
    /// file, which is decided whole).
    NotPending { path: PathBuf },
}

impl std::fmt::Display for ChangesetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict { path } => {
                let path = path.display().to_string();
                f.write_str(&tr!("editor-changeset-conflict", path = path))
            }
            Self::NoSuchFile { path } => {
                let path = path.display().to_string();
                f.write_str(&tr!("editor-changeset-no-such-file", path = path))
            }
            Self::NotPending { path } => {
                let path = path.display().to_string();
                f.write_str(&tr!("editor-changeset-not-pending", path = path))
            }
        }
    }
}

impl std::error::Error for ChangesetError {}

/// Hunk counts of one file, or the totals of a changeset.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub hunks: usize,
    pub pending: usize,
    pub accepted: usize,
    pub rejected: usize,
    /// Hunks whose text changed under them; they can only be rejected.
    pub stale: usize,
}

impl Counts {
    fn add(&mut self, other: Counts) {
        self.hunks += other.hunks;
        self.pending += other.pending;
        self.accepted += other.accepted;
        self.rejected += other.rejected;
        self.stale += other.stale;
    }
}

/// One file of a changeset, as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub path: PathBuf,
    /// A file the turn creates; it counts as one hunk.
    pub is_new: bool,
    /// A file the turn deletes; it counts as one hunk.
    pub is_deleted: bool,
    /// The buffer is gone, so `counts` is as last read.
    pub missing: bool,
    pub counts: Counts,
    /// Whether `counts` was ever read; true for every file added.
    pub counts_known: bool,
}

/// The totals over every file.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub counts: Counts,
}

/// What reverting did to one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevertOutcome {
    /// Back to its text before the turn, by one new transaction restoring it
    /// (`reapplied` is always true until the buffer can undo by id), or, for a
    /// new file, by removing it.
    Reverted { path: PathBuf, reapplied: bool },
    /// Edited since the last accept; [`Changeset::revert_forced`] overwrites.
    NeedsConfirm { path: PathBuf },
    /// The file's buffer is gone; nothing to revert. For a deleted file:
    /// its path holds other text again, the user's, left as it is.
    Conflict { path: PathBuf },
}

enum Kind {
    Existing {
        buffer: BufferId,
        proposal: Rc<RefCell<ProposedChange>>,
        checkpoint: Option<Checkpoint>,
        /// The counts last read, for when the buffer is missing.
        last: Option<Counts>,
    },
    New {
        text: String,
        state: NewState,
    },
    /// A file the turn deletes, made against `expected`, the text the user's
    /// file must still hold.
    Deleted {
        expected: String,
        state: DeletedState,
    },
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum NewState {
    Pending,
    /// The path exists (add/add): it can only be rejected.
    Stale,
    /// `version` is the buffer's as accepted or reopened; `None` once it
    /// held text other than the file's proposal when it was bound, so it
    /// counts as edited whatever its version.
    Accepted {
        buffer: BufferId,
        version: Option<Version>,
    },
    Rejected,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum DeletedState {
    Pending,
    /// The user's text is no longer the one the deletion was made against
    /// (delete/modify): it can only be rejected.
    Stale,
    /// `removed`: the file was deleted by the accept; not when the user had
    /// deleted it already, and the accept changed nothing.
    Accepted {
        removed: bool,
    },
    Rejected,
}

/// What the first accept in a file recorded.
struct Checkpoint {
    text: String,
    /// The hunks at the first accept, in the coordinates of `text`.
    edits: Vec<(Range<usize>, Arc<str>)>,
    transactions: Vec<TransactionId>,
    /// The buffer's version after the last accept.
    after: Version,
    /// Whether anything else edited between accepts.
    interleaved: bool,
    /// Whether the buffer held changes beyond this changeset's hunks when
    /// they were accepted (another proposal's, say): a revert then undoes
    /// the hunks one by one and leaves the rest of the text be.
    foreign: bool,
}

struct File {
    path: PathBuf,
    kind: Kind,
}

pub struct Changeset {
    turn_id: String,
    origin: Origin,
    files: Vec<File>,
    /// What a first accept made by the host's own editors would checkpoint,
    /// per file, taken by [`Changeset::arm`].
    armed: Vec<(PathBuf, Checkpoint)>,
    /// The hunks' statuses per file as last observed, for following a file
    /// whose tab was closed and reopened ([`Changeset::rebind`]).
    memo: Vec<(PathBuf, Vec<fe_buffer::HunkView>)>,
    /// The files detached as their buffer went ([`Changeset::detach`]).
    detached: Vec<(PathBuf, DetachedHunks)>,
}

/// A proposal's hunks as they stood as their buffer went, decided or not,
/// with the buffer's text then, which their ranges are in: what makes the
/// proposal again on the file's next buffer ([`DetachedHunks::restore`]).
#[derive(Clone, Debug)]
pub struct DetachedHunks {
    base: String,
    hunks: Vec<HunkView>,
}

impl DetachedHunks {
    /// `proposal`'s hunks as they stand in `snapshot`, its buffer's text as
    /// the buffer goes; `None` if it has none.
    pub fn of(proposal: &ProposedChange, snapshot: &BufferSnapshot) -> Option<Self> {
        let hunks = proposal.hunks(snapshot);
        (!hunks.is_empty()).then(|| Self {
            base: snapshot.text().to_string(),
            hunks,
        })
    }

    /// The text the hunks' ranges are in.
    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn hunks(&self) -> &[HunkView] {
        &self.hunks
    }

    /// Whether a hunk is still to decide: pending, or stale until rejected.
    pub fn undecided(&self) -> bool {
        (self.hunks.iter())
            .any(|hunk| matches!(hunk.status, HunkStatus::Pending | HunkStatus::Stale))
    }

    /// The proposal made again on `current`, the file's text now, under
    /// `origin`, as the record says, without editing the buffer. Each
    /// hunk is placed by the placement rule ([`Placement`]) and is then
    /// what it was: an accepted one stays accepted wherever it's placed,
    /// whatever its text became (unplaced, it has no range); a pending one
    /// with its old text there stays pending; a rejected one stays
    /// rejected; any other is stale for good (a hunk over edits that were
    /// discarded).
    pub fn restore(&self, current: &BufferSnapshot, origin: Origin) -> ProposedChange {
        let rows = self.rows(&current.text().to_string());
        remake(current, rows, origin)
            .expect("a placed pending hunk holds its old text")
            .proposal
    }

    /// The hunks placed on `now` ([`DetachedHunks::restore`]).
    fn rows(&self, now: &str) -> Vec<Row> {
        let placement = Placement::new(&self.base, now);
        let mut placed_end = 0;
        (self.hunks.iter())
            .map(|hunk| {
                let at = (placement.place(hunk.range.clone()))
                    .filter(|at| at.start >= placed_end && now.get(at.clone()).is_some());
                let holds = |text: &str| at.as_ref().is_some_and(|at| now[at.clone()] == *text);
                let status = match hunk.status {
                    HunkStatus::Accepted | HunkStatus::Rejected => hunk.status,
                    HunkStatus::Pending if holds(&hunk.old_text) => HunkStatus::Pending,
                    _ => HunkStatus::Stale,
                };
                if let Some(at) = &at {
                    placed_end = at.end;
                }
                Row {
                    at,
                    old_text: hunk.old_text.clone(),
                    new_text: hunk.new_text.clone(),
                    status,
                }
            })
            .collect()
    }
}

impl Changeset {
    pub fn new(turn_id: impl Into<String>, origin: Origin) -> Self {
        Self {
            turn_id: turn_id.into(),
            origin,
            files: Vec::new(),
            armed: Vec::new(),
            memo: Vec::new(),
            detached: Vec::new(),
        }
    }

    pub fn turn_id(&self) -> &str {
        &self.turn_id
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Adds a file the turn proposes edits to, after the files added so far.
    pub fn add_file(
        &mut self,
        path: impl Into<PathBuf>,
        buffer: BufferId,
        proposal: Rc<RefCell<ProposedChange>>,
    ) {
        let last = Some(stored_counts(&proposal.borrow()));
        self.files.push(File {
            path: path.into(),
            kind: Kind::Existing {
                buffer,
                proposal,
                checkpoint: None,
                last,
            },
        });
    }

    /// As [`Changeset::add_file`], also reading the hunk counts from
    /// the buffer in `set`, so they are known even if it later vanishes.
    pub fn add_file_seen(
        &mut self,
        set: &mut impl BufferSet,
        path: impl Into<PathBuf>,
        buffer: BufferId,
        proposal: Rc<RefCell<ProposedChange>>,
    ) {
        let counts = set
            .buffer_mut(buffer)
            .map(|buf| count(&proposal.borrow().hunks(buf.current())));
        self.add_file(path, buffer, proposal);
        if let Some(File {
            kind: Kind::Existing { last, .. },
            ..
        }) = self.files.last_mut()
            && counts.is_some()
        {
            *last = counts;
        }
    }

    /// Adds a file the turn creates, with its whole `text`. Its path must
    /// not exist, on disk or as a buffer: it is checked as the changeset is
    /// listed and again at accept, and a file there makes it stale
    /// (add/add), so it can only be rejected.
    pub fn add_new_file(&mut self, path: impl Into<PathBuf>, text: impl Into<String>) {
        self.files.push(File {
            path: path.into(),
            kind: Kind::New {
                text: text.into(),
                state: NewState::Pending,
            },
        });
    }

    /// Adds a file the turn deletes, made against `expected`, the text the
    /// user's file must still hold: checked as the changeset is listed and
    /// again at accept. Edited since (delete/modify), the deletion is stale,
    /// so it can only be rejected; already deleted, accepting it changes
    /// nothing and decides it.
    pub fn add_deleted_file(&mut self, path: impl Into<PathBuf>, expected: impl Into<String>) {
        self.files.push(File {
            path: path.into(),
            kind: Kind::Deleted {
                expected: expected.into(),
                state: DeletedState::Pending,
            },
        });
    }

    /// Makes the pending new file or deletion at `path` stale for good, as
    /// one saved stale is restored: shown and rejectable, never acceptable,
    /// whatever the file does later.
    pub fn set_stale(&mut self, path: &Path) {
        for file in self.files.iter_mut().filter(|file| file.path == path) {
            match &mut file.kind {
                Kind::New {
                    state: state @ NewState::Pending,
                    ..
                } => *state = NewState::Stale,
                Kind::Deleted {
                    state: state @ DeletedState::Pending,
                    ..
                } => *state = DeletedState::Stale,
                _ => {}
            }
        }
    }

    /// Takes out the new file or deletion at `path` if it is undecided
    /// (pending or stale), nothing having been done for it: so its path
    /// can be proposed again another way. Whether it was taken out.
    pub fn remove_undecided(&mut self, path: &Path) -> bool {
        let undecided = |file: &File| {
            file.path == path
                && matches!(
                    file.kind,
                    Kind::New {
                        state: NewState::Pending | NewState::Stale,
                        ..
                    } | Kind::Deleted {
                        state: DeletedState::Pending | DeletedState::Stale,
                        ..
                    }
                )
        };
        let before = self.files.len();
        self.files.retain(|file| !undecided(file));
        self.files.len() != before
    }

    /// The buffer and the shared proposal of the existing file `path`, for a
    /// host that shows the proposal in the file's editor. `None` for a new
    /// file or one not in the changeset.
    pub fn proposal(&self, path: &Path) -> Option<(BufferId, Rc<RefCell<ProposedChange>>)> {
        self.files.iter().find_map(|file| match &file.kind {
            Kind::Existing {
                buffer, proposal, ..
            } if file.path == path => Some((*buffer, proposal.clone())),
            _ => None,
        })
    }

    /// For a host whose editors accept hunks by themselves: records what the
    /// first accept in `path` would checkpoint, from the buffer as it is now.
    /// Call it before editors can accept, and again after the buffer changed;
    /// then [`Changeset::adopt_accept`] files the accept under the
    /// checkpoint, so [`Changeset::revert`] covers it.
    pub fn arm(&mut self, set: &mut impl BufferSet, path: &Path) {
        let Some(File {
            kind:
                Kind::Existing {
                    buffer,
                    proposal,
                    checkpoint: None,
                    ..
                },
            ..
        }) = self.files.iter().find(|file| file.path == path)
        else {
            return;
        };
        let Some(buf) = set.buffer_mut(*buffer) else {
            return;
        };
        if (self.armed.iter()).any(|(armed, cp)| armed == path && cp.after == buf.version()) {
            return;
        }
        let Some(fresh) = prepare(&None, &proposal.borrow(), buf).fresh else {
            return;
        };
        self.armed.retain(|(armed, _)| armed != path);
        self.armed.push((path.to_path_buf(), fresh));
    }

    /// Files an accept of `transaction` that a host's editor made in `path`
    /// under the checkpoint. Returns whether it could: not if the file was
    /// not [armed](Changeset::arm) before its first accept.
    pub fn adopt_accept(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
        hunk: HunkId,
        transaction: Option<TransactionId>,
    ) -> bool {
        let Some(File {
            kind:
                Kind::Existing {
                    buffer,
                    proposal,
                    checkpoint,
                    last,
                },
            ..
        }) = self.files.iter_mut().find(|file| file.path == path)
        else {
            return false;
        };
        let Some(buf) = set.buffer_mut(*buffer) else {
            return false;
        };
        let hunks = proposal.borrow().hunks(buf.current());
        // Only the hunks of this changeset's own proposal: an earlier turn's
        // proposal may still be shown by the editor, and what it changed is
        // not this turn's to revert.
        if !hunks.iter().any(|shown| shown.id == hunk) {
            if let Some(cp) = checkpoint {
                cp.foreign = true;
            }
            return false;
        }
        *last = Some(count(&hunks));
        let fresh = match self.armed.iter().position(|(armed, _)| armed == path) {
            Some(at) => Some(self.armed.remove(at).1),
            None => None,
        };
        if checkpoint.is_none() && fresh.is_none() {
            return false;
        }
        commit(
            checkpoint,
            Prep {
                fresh,
                interleaved: false,
            },
            buf,
            transaction.as_slice(),
            true,
        );
        if let Some(cp) = checkpoint
            && without_accepted(buf, &hunks).is_none_or(|before| before != cp.text)
        {
            cp.foreign = true;
        }
        true
    }

    /// Notes edits made since the last accept, which a revert must ask
    /// about. Call it whenever a buffer may have changed.
    pub fn observe(&mut self, set: &mut impl BufferSet) {
        let mut memo = Vec::new();
        for file in &mut self.files {
            let Kind::Existing {
                buffer,
                proposal,
                checkpoint,
                ..
            } = &mut file.kind
            else {
                continue;
            };
            let Some(buf) = set.buffer_mut(*buffer) else {
                continue;
            };
            if let Some(cp) = checkpoint
                && buf.version() != cp.after
            {
                cp.interleaved = true;
            }
            let hunks = proposal.borrow().hunks(buf.current());
            memo.push((file.path.clone(), hunks));
        }
        for (path, hunks) in memo {
            match self.memo.iter_mut().find(|(known, _)| *known == path) {
                Some(known) => known.1 = hunks,
                None => self.memo.push((path, hunks)),
            }
        }
    }

    /// Follows the accepted new file `path` to `buffer`, a reopened buffer
    /// of it whose accepted one is gone, so Revert Turn removes that buffer
    /// and asks first if it was edited, as the accepted one was.
    ///
    /// # Errors
    /// [`ChangesetError::NotPending`] if `path` is not an accepted new
    /// file; [`ChangesetError::Conflict`] if `buffer` is missing.
    pub fn rebind_new(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
        buffer: BufferId,
    ) -> Result<(), ChangesetError> {
        let file = self.file_mut(path)?;
        let not_pending = || ChangesetError::NotPending {
            path: path.to_path_buf(),
        };
        let Kind::New { text, state } = &mut file.kind else {
            return Err(not_pending());
        };
        let NewState::Accepted { buffer: held, .. } = *state else {
            return Err(not_pending());
        };
        if held == buffer || set.buffer_mut(held).is_some() {
            return Ok(());
        }
        let buf = set.buffer_mut(buffer).ok_or(ChangesetError::Conflict {
            path: path.to_path_buf(),
        })?;
        // Text other than the proposal's was saved or typed before: it is
        // an edit a revert asks about.
        let untouched = buf.text().to_string() == *text;
        *state = NewState::Accepted {
            buffer,
            version: untouched.then(|| buf.version()),
        };
        Ok(())
    }

    /// Follows `path` to `buffer`, a reopened buffer of the file whose
    /// previous one is gone: if it holds the text the file had before any
    /// accept, the proposal is made again on it, every hunk pending.
    ///
    /// # Errors
    /// [`ChangesetError::Conflict`] if `buffer` is missing, or holds other
    /// text. Then nothing changes.
    pub fn rebind(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
        buffer: BufferId,
    ) -> Result<(), ChangesetError> {
        let conflict = || ChangesetError::Conflict {
            path: path.to_path_buf(),
        };
        let file = (self.files.iter())
            .find(|file| file.path == path)
            .ok_or_else(|| ChangesetError::NoSuchFile {
                path: path.to_path_buf(),
            })?;
        let Kind::Existing {
            buffer: held,
            proposal,
            ..
        } = &file.kind
        else {
            return Err(ChangesetError::NotPending {
                path: path.to_path_buf(),
            });
        };
        if *held == buffer {
            return Ok(());
        }
        let buf = set.buffer_mut(buffer).ok_or_else(conflict)?;
        let hunks = (self.memo.iter())
            .find(|(known, _)| known == path)
            .map(|(_, hunks)| hunks.clone())
            .ok_or_else(conflict)?;
        // The hunks as they stood when the tab closed must be where they
        // were: the accepted ones with their new text in place, the others
        // with their old text (or one typed by hand that equals the new).
        let now = buf.text().to_string();
        let at = |range: &Range<usize>| now.get(range.clone());
        let in_place = hunks.iter().all(|hunk| match hunk.status {
            HunkStatus::Accepted => at(&hunk.range) == Some(&*hunk.new_text),
            HunkStatus::Stale => true,
            // Whatever the user left in a rejected hunk's place stays.
            HunkStatus::Rejected => at(&hunk.range).is_some(),
            _ => {
                let shown = at(&hunk.range);
                shown == Some(&*hunk.old_text) || shown == Some(&*hunk.new_text)
            }
        });
        // Stale hunks, and hunks that overlap or share an insertion point,
        // can't be given back their identities: refuse before touching
        // the buffer.
        let ordered = hunks.windows(2).all(|pair| {
            let (a, b) = (&pair[0].range, &pair[1].range);
            a.end <= b.start && !(a.is_empty() && b.is_empty() && a.start == b.start)
        });
        let stale = hunks.iter().any(|hunk| hunk.status == HunkStatus::Stale);
        if !in_place || !ordered || stale {
            return Err(conflict());
        }
        let rows = (hunks.iter())
            .map(|hunk| Row {
                at: Some(hunk.range.clone()),
                // A pending hunk's old text may be one typed by hand that
                // equals the new, and a rejected one's what the user left.
                old_text: match hunk.status {
                    HunkStatus::Accepted => hunk.old_text.clone(),
                    _ => now[hunk.range.clone()].into(),
                },
                new_text: hunk.new_text.clone(),
                status: hunk.status,
            })
            .collect();
        let origin = proposal.borrow().origin().clone();
        let remade = remake(buf.current(), rows, origin).map_err(|_| conflict())?;
        self.bind(path, buffer, buf, remade);
        Ok(())
    }

    /// Takes `remade`, the proposal of `path` made again on `buf`, the
    /// buffer `buffer`, for the file's: the same shared proposal now holds
    /// it, and the checkpoint follows its accepts.
    fn bind(&mut self, path: &Path, buffer: BufferId, buf: &Buffer, remade: Remade) {
        let Some(File {
            kind:
                Kind::Existing {
                    buffer: held,
                    proposal,
                    checkpoint,
                    last,
                },
            ..
        }) = self.files.iter_mut().find(|file| file.path == path)
        else {
            return;
        };
        let Remade {
            proposal: fresh,
            before,
        } = remade;
        let hunks = fresh.hunks(buf.current());
        *last = Some(count(&hunks));
        *proposal.borrow_mut() = fresh;
        *held = buffer;
        let version = buf.version();
        match checkpoint {
            Some(cp) => {
                // Text outside the hunks, saved, or an accepted hunk's
                // edited, is still to be asked about.
                cp.interleaved |= before.as_ref() != Some(&cp.text);
                cp.transactions.clear();
                cp.after = version;
            }
            None => {
                if let Some(at) = self.armed.iter().position(|(armed, _)| armed == path) {
                    let mut kept = self.armed.remove(at).1;
                    // Armed on other text: armed again at the next sync.
                    if before.as_ref() == Some(&kept.text) {
                        kept.after = version;
                        self.armed.push((path.to_path_buf(), kept));
                    }
                }
            }
        }
        match self.memo.iter_mut().find(|(known, _)| known == path) {
            Some(known) => known.1 = hunks,
            None => self.memo.push((path.to_path_buf(), hunks)),
        }
    }

    /// Follows `path` to the buffer [`BufferSet::load`] gives for it when
    /// the one it held is gone, as [`Changeset::rebind`] follows a reopened
    /// tab. A file whose buffer is still there, a new file and one not in
    /// the changeset are left be.
    ///
    /// # Errors
    /// [`ChangesetError::Conflict`] if the file can't be loaded, or its text
    /// isn't the one the turn proposed to (see [`Changeset::rebind`]).
    pub fn follow(&mut self, set: &mut impl BufferSet, path: &Path) -> Result<(), ChangesetError> {
        let Some((held, _)) = self.proposal(path) else {
            return Ok(());
        };
        if set.buffer_mut(held).is_some() {
            return Ok(());
        }
        let buffer = set.load(path).ok_or_else(|| ChangesetError::Conflict {
            path: path.to_path_buf(),
        })?;
        self.rebind(set, path, buffer)
    }

    /// Records the hunks of each existing file whose proposal is on
    /// `buffer` as they stand in `snapshot`, its text as its last editor
    /// closed and it went: every hunk, decided or not, with that text as
    /// the base of their ranges, for [`Changeset::reattach`] to make them
    /// again on the file's next buffer. A file with no hunks isn't recorded.
    pub fn detach(&mut self, buffer: BufferId, snapshot: &BufferSnapshot) {
        for file in &mut self.files {
            let Kind::Existing {
                buffer: held,
                proposal,
                last,
                ..
            } = &mut file.kind
            else {
                continue;
            };
            if *held != buffer {
                continue;
            }
            let detached = DetachedHunks::of(&proposal.borrow(), snapshot);
            *last = Some(
                detached
                    .as_ref()
                    .map_or_else(Counts::default, |d| count(&d.hunks)),
            );
            self.detached.retain(|(known, _)| *known != file.path);
            (self.detached).extend(detached.map(|detached| (file.path.clone(), detached)));
        }
    }

    /// Each file detached ([`Changeset::detach`]) and not made again yet:
    /// its path, the text its hunks' ranges are in, and its hunks.
    pub fn detached(&self) -> impl Iterator<Item = (&Path, &str, &[HunkView])> + '_ {
        (self.detached.iter())
            .map(|(path, detached)| (path.as_path(), detached.base.as_str(), &detached.hunks[..]))
    }

    /// Takes `detached`, the hunks of `proposal` as its buffer went, kept
    /// by whoever held the proposal before this changeset took it, as
    /// [`Changeset::detach`] would have recorded them: the file comes back
    /// as recorded ([`Changeset::reattach`]). Whether one of its files
    /// holds `proposal`.
    pub fn adopt_detached(
        &mut self,
        proposal: &Rc<RefCell<ProposedChange>>,
        detached: DetachedHunks,
    ) -> bool {
        let file = (self.files.iter_mut()).find(|file| {
            matches!(&file.kind, Kind::Existing { proposal: held, .. } if Rc::ptr_eq(held, proposal))
        });
        let Some(File {
            path,
            kind: Kind::Existing { last, .. },
        }) = file
        else {
            return false;
        };
        *last = Some(count(&detached.hunks));
        let path = path.clone();
        self.detached.retain(|(known, _)| *known != path);
        self.detached.push((path, detached));
        true
    }

    /// Forgets what was detached: the files' hunks were all decided as
    /// recorded.
    pub fn forget_detached(&mut self) {
        self.detached.clear();
    }

    /// Makes the hunks of `path`, detached as its last editor closed
    /// ([`Changeset::detach`]), again on `buffer`, a new buffer of the
    /// file, as the record of them says, whatever was known of them
    /// before: each hunk is placed on the text now by the placement rule
    /// ([`Placement`]), and is then what it was when detached. An accepted
    /// one stays accepted wherever it's placed, whatever its text became
    /// (unplaced, it has no range); a pending one with its old text there
    /// stays pending; a rejected one stays rejected; any other is stale for
    /// good (a hunk over edits that were discarded). The buffer isn't
    /// edited ([`remake`]), so another proposal on it keeps its hunks.
    /// Whoever holds the proposal follows, and the checkpoint keeps what
    /// the turn accepted for Revert Turn, which asks first unless the text
    /// is the accepts' as they landed.
    ///
    /// # Errors
    /// [`ChangesetError::NoSuchFile`] if `path` isn't detached,
    /// [`ChangesetError::Conflict`] if `buffer` is missing. Then nothing
    /// changes.
    pub fn reattach(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
        buffer: BufferId,
    ) -> Result<(), ChangesetError> {
        let conflict = || ChangesetError::Conflict {
            path: path.to_path_buf(),
        };
        let at = (self.detached.iter())
            .position(|(known, _)| known == path)
            .ok_or_else(|| ChangesetError::NoSuchFile {
                path: path.to_path_buf(),
            })?;
        let Some((_, proposal)) = self.proposal(path) else {
            return Err(ChangesetError::NoSuchFile {
                path: path.to_path_buf(),
            });
        };
        let buf = set.buffer_mut(buffer).ok_or_else(conflict)?;
        let detached = self.detached.remove(at).1;
        let rows = detached.rows(&buf.text().to_string());
        let origin = proposal.borrow().origin().clone();
        let remade = remake(buf.current(), rows, origin).map_err(|_| conflict())?;
        self.bind(path, buffer, buf, remade);
        Ok(())
    }

    /// The file `path` is now, the editor of `buffer` having renamed it or
    /// saved it as another: each existing file whose proposal is on it is
    /// that file from now on, unless the changeset has a file of that name.
    pub fn rename_buffer(&mut self, buffer: BufferId, path: &Path) {
        if self.files.iter().any(|file| file.path == path) {
            return;
        }
        let Some(file) = (self.files.iter_mut()).find(
            |file| matches!(&file.kind, Kind::Existing { buffer: held, .. } if *held == buffer),
        ) else {
            return;
        };
        let old = std::mem::replace(&mut file.path, path.to_path_buf());
        let renamed = |known: &mut PathBuf| {
            if *known == old {
                *known = path.to_path_buf();
            }
        };
        self.armed.iter_mut().for_each(|(known, _)| renamed(known));
        self.memo.iter_mut().for_each(|(known, _)| renamed(known));
        self.detached
            .iter_mut()
            .for_each(|(known, _)| renamed(known));
    }

    /// The buffers its existing files' proposals are on, as last bound.
    pub fn buffers(&self) -> impl Iterator<Item = BufferId> + '_ {
        self.proposals().map(|(_, buffer, _)| buffer)
    }

    /// Each existing file's path, the buffer its proposal is on as last
    /// bound, and the proposal.
    pub fn proposals(
        &self,
    ) -> impl Iterator<Item = (&Path, BufferId, &Rc<RefCell<ProposedChange>>)> + '_ {
        self.files.iter().filter_map(|file| match &file.kind {
            Kind::Existing {
                buffer, proposal, ..
            } => Some((file.path.as_path(), *buffer, proposal)),
            Kind::New { .. } | Kind::Deleted { .. } => None,
        })
    }

    /// The new files it proposes still pending.
    pub fn pending_new_files(&self) -> impl Iterator<Item = &Path> + '_ {
        (self.files.iter())
            .filter(|file| {
                matches!(
                    file.kind,
                    Kind::New {
                        state: NewState::Pending,
                        ..
                    }
                )
            })
            .map(|file| file.path.as_path())
    }

    /// The whole text of the new file `path`, if it is one.
    pub fn new_file_text(&self, path: &Path) -> Option<&str> {
        self.files.iter().find_map(|file| match &file.kind {
            Kind::New { text, .. } if file.path == path => Some(text.as_str()),
            _ => None,
        })
    }

    /// The text the deletion of `path` was made against, if it is one.
    pub fn deleted_file_text(&self, path: &Path) -> Option<&str> {
        self.files.iter().find_map(|file| match &file.kind {
            Kind::Deleted { expected, .. } if file.path == path => Some(expected.as_str()),
            _ => None,
        })
    }

    /// The files in insertion order with their counts.
    pub fn files(&mut self, set: &mut impl BufferSet) -> Vec<FileEntry> {
        self.files
            .iter_mut()
            .map(|file| FileEntry {
                path: file.path.clone(),
                is_new: matches!(file.kind, Kind::New { .. }),
                is_deleted: matches!(file.kind, Kind::Deleted { .. }),
                missing: file.is_missing(set),
                counts: file.counts(set),
                counts_known: file.counts_known(),
            })
            .collect()
    }

    pub fn summary(&mut self, set: &mut impl BufferSet) -> Summary {
        let mut summary = Summary::default();
        for file in &mut self.files {
            summary.files += 1;
            summary.counts.add(file.counts(set));
        }
        summary
    }

    /// Whether no hunk of any file is pending any more.
    pub fn is_resolved(&self) -> bool {
        self.files.iter().all(|file| match &file.kind {
            Kind::Existing { proposal, .. } => proposal.borrow().is_resolved(),
            Kind::New { state, .. } => !matches!(state, NewState::Pending | NewState::Stale),
            Kind::Deleted { state, .. } => {
                !matches!(state, DeletedState::Pending | DeletedState::Stale)
            }
        })
    }

    /// Accepts one pending hunk of `path`. The transaction is `None` for a
    /// hunk that changes nothing (a restored deletion already done); it is
    /// accepted all the same.
    ///
    /// # Errors
    /// [`ChangesetError::Conflict`] if the buffer is missing or the hunk's
    /// text moved, [`ChangesetError::NotPending`] if it is decided or unknown.
    pub fn accept_hunk(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
        hunk: HunkId,
    ) -> Result<Option<TransactionId>, ChangesetError> {
        let file = self.file_mut(path)?;
        let Kind::Existing {
            buffer,
            proposal,
            checkpoint,
            last,
        } = &mut file.kind
        else {
            return Err(ChangesetError::NotPending {
                path: file.path.clone(),
            });
        };
        let conflict = || ChangesetError::Conflict {
            path: path.to_path_buf(),
        };
        let buf = set.buffer_mut(*buffer).ok_or_else(conflict)?;
        let mut proposal = proposal.borrow_mut();
        let prep = prepare(checkpoint, &proposal, buf);
        let result = proposal.accept_as(buf, hunk, Origin::User);
        *last = Some(count(&proposal.hunks(buf.current())));
        match result {
            Ok(id) => {
                commit(checkpoint, prep, buf, &[id], true);
                Ok(Some(id))
            }
            // Accepted, but it changed nothing: no transaction, yet the
            // checkpoint keeps the hunk so a revert rebuilds it pending.
            Err(ProposalError::NoChange) => {
                commit(checkpoint, prep, buf, &[], true);
                Ok(None)
            }
            Err(ProposalError::Stale) => Err(conflict()),
            Err(ProposalError::NotPending) => Err(ChangesetError::NotPending {
                path: path.to_path_buf(),
            }),
        }
    }

    /// Rejects one hunk of `path`; the buffer is untouched.
    ///
    /// # Errors
    /// [`ChangesetError::Conflict`] if the buffer is missing (nothing changes),
    /// [`ChangesetError::NotPending`] if it is decided or unknown.
    pub fn reject_hunk(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
        hunk: HunkId,
    ) -> Result<(), ChangesetError> {
        let file = self.file_mut(path)?;
        match &mut file.kind {
            Kind::Existing {
                buffer,
                proposal,
                last,
                ..
            } => {
                let buf = set.buffer_mut(*buffer).ok_or_else(|| conflict_for(path))?;
                let mut proposal = proposal.borrow_mut();
                let result = proposal
                    .reject(hunk)
                    .map_err(|_| ChangesetError::NotPending {
                        path: path.to_path_buf(),
                    });
                *last = Some(count(&proposal.hunks(buf.current())));
                result
            }
            Kind::New { .. } | Kind::Deleted { .. } => Err(ChangesetError::NotPending {
                path: path.to_path_buf(),
            }),
        }
    }

    /// Accepts every pending hunk of `path`, or none: a file with a stale
    /// hunk or a missing buffer is a conflict and is left as it was.
    ///
    /// # Errors
    /// [`ChangesetError::Conflict`], [`ChangesetError::NoSuchFile`].
    pub fn accept_file(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
    ) -> Result<Vec<TransactionId>, ChangesetError> {
        let file = self.file_mut(path)?;
        file.accept(set)
    }

    /// Rejects every pending hunk of `path`.
    ///
    /// # Errors
    /// [`ChangesetError::NoSuchFile`]; [`ChangesetError::Conflict`] if the
    /// buffer is missing, since the hunks can't be listed without it.
    pub fn reject_file(
        &mut self,
        set: &mut impl BufferSet,
        path: &Path,
    ) -> Result<(), ChangesetError> {
        self.file_mut(path)?.reject(set)
    }

    /// Accepts every file, carrying on past a conflicting one. One result per
    /// file, in order.
    pub fn accept_all(
        &mut self,
        set: &mut impl BufferSet,
    ) -> Vec<(PathBuf, Result<Vec<TransactionId>, ChangesetError>)> {
        self.files
            .iter_mut()
            .map(|file| (file.path.clone(), file.accept(set)))
            .collect()
    }

    /// Rejects every pending hunk of every file; no text is touched. A file
    /// whose buffer is missing reports a conflict and the rest carry on.
    pub fn reject_all(
        &mut self,
        set: &mut impl BufferSet,
    ) -> Vec<(PathBuf, Result<(), ChangesetError>)> {
        self.files
            .iter_mut()
            .map(|file| (file.path.clone(), file.reject(set)))
            .collect()
    }

    /// Undoes what this changeset accepted, per file; see the module docs.
    /// Files with nothing accepted are left out.
    pub fn revert(&mut self, set: &mut impl BufferSet) -> Vec<RevertOutcome> {
        self.revert_with(set, false)
    }

    /// As [`Changeset::revert`], but a file edited since is restored too.
    pub fn revert_forced(&mut self, set: &mut impl BufferSet) -> Vec<RevertOutcome> {
        self.revert_with(set, true)
    }

    fn revert_with(&mut self, set: &mut impl BufferSet, force: bool) -> Vec<RevertOutcome> {
        let mut out = Vec::new();
        for file in &mut self.files {
            let path = file.path.clone();
            match &mut file.kind {
                Kind::Existing {
                    buffer,
                    proposal,
                    checkpoint,
                    last,
                } => {
                    let Some(cp) = checkpoint.as_ref() else {
                        continue;
                    };
                    let Some(buf) = set.buffer_mut(*buffer) else {
                        out.push(RevertOutcome::Conflict { path });
                        continue;
                    };
                    if cp.foreign {
                        // Other changes are in the text: undo this turn's
                        // hunks and leave the rest be.
                        let hunks = proposal.borrow().hunks(buf.current());
                        let accepted: Vec<_> = (hunks.iter())
                            .filter(|hunk| hunk.status == HunkStatus::Accepted)
                            .collect();
                        let undo: Vec<_> = (accepted.iter().copied())
                            .filter(|hunk| {
                                buf.text().slice_to_string(hunk.range.clone()) == *hunk.new_text
                            })
                            .collect();
                        // A hunk edited since can't be undone by itself.
                        if undo.len() != accepted.len() && !force {
                            out.push(RevertOutcome::NeedsConfirm { path });
                            continue;
                        }
                        if !undo.is_empty() {
                            let edits: Vec<_> = (undo.iter())
                                .map(|hunk| (hunk.range.clone(), hunk.old_text.clone()))
                                .collect();
                            buf.with_transaction_aside(|buf| buf.edit(edits, Origin::User));
                        }
                        for hunk in &undo {
                            proposal.borrow_mut().reset_to_pending(hunk.id).ok();
                        }
                        *last = Some(count(&proposal.borrow().hunks(buf.current())));
                        if undo.len() == accepted.len() {
                            *checkpoint = None;
                            out.push(RevertOutcome::Reverted {
                                path,
                                reapplied: true,
                            });
                        } else {
                            // What can't be undone keeps the checkpoint.
                            out.push(RevertOutcome::Conflict { path });
                        }
                        continue;
                    }
                    let clean = !cp.interleaved && buf.version() == cp.after;
                    if !clean && !force {
                        out.push(RevertOutcome::NeedsConfirm { path });
                        continue;
                    }
                    if buf.text().to_string() != cp.text {
                        let len = buf.len();
                        buf.with_transaction_aside(|buf| {
                            buf.edit([(0..len, cp.text.as_str())], Origin::User)
                        });
                    }
                    let cp = checkpoint.take().expect("checked above");
                    let fresh = ProposedChange::from_edits_keeping_noops(
                        buf.current(),
                        cp.edits,
                        proposal.borrow().origin().clone(),
                    );
                    *last = Some(count(&fresh.hunks(buf.current())));
                    *proposal.borrow_mut() = fresh;
                    out.push(RevertOutcome::Reverted {
                        path,
                        reapplied: true,
                    });
                }
                Kind::New { state, .. } => {
                    let NewState::Accepted { buffer, version } = *state else {
                        continue;
                    };
                    let edited = set
                        .buffer_mut(buffer)
                        .is_some_and(|buf| Some(buf.version()) != version);
                    if edited && !force {
                        out.push(RevertOutcome::NeedsConfirm { path });
                        continue;
                    }
                    if !set.remove(buffer) && set.buffer_mut(buffer).is_some() {
                        out.push(RevertOutcome::Conflict { path });
                        continue;
                    }
                    *state = NewState::Pending;
                    out.push(RevertOutcome::Reverted {
                        path,
                        reapplied: false,
                    });
                }
                // A file the accept deleted comes back as a buffer holding
                // its text, unsaved, as an accepted new file is one: saving
                // it makes the file again. One the user had deleted already
                // had nothing done to it. A path the user has filled again
                // since, on disk or in a buffer, is theirs: back with the
                // deleted text already, nothing is made; with other text, a
                // conflict, never a second buffer over their work.
                Kind::Deleted { expected, state } => {
                    if *state != (DeletedState::Accepted { removed: true }) {
                        continue;
                    }
                    let held = FilePrecondition::Text(expected.as_str().into());
                    let restored = match set.file_now(&path) {
                        FileNow::Absent => set.create(&path, expected).is_some(),
                        now => now.check(&held) == PreconditionCheck::Holds,
                    };
                    if !restored {
                        out.push(RevertOutcome::Conflict { path });
                        continue;
                    }
                    *state = DeletedState::Pending;
                    out.push(RevertOutcome::Reverted {
                        path,
                        reapplied: false,
                    });
                }
            }
        }
        out
    }

    fn file_mut(&mut self, path: &Path) -> Result<&mut File, ChangesetError> {
        self.files
            .iter_mut()
            .find(|file| file.path == path)
            .ok_or_else(|| ChangesetError::NoSuchFile {
                path: path.to_path_buf(),
            })
    }
}

impl File {
    fn is_missing(&self, set: &mut impl BufferSet) -> bool {
        match &self.kind {
            Kind::Existing { buffer, .. } => set.buffer_mut(*buffer).is_none(),
            Kind::New { state, .. } => match *state {
                NewState::Accepted { buffer, .. } => set.buffer_mut(buffer).is_none(),
                _ => false,
            },
            Kind::Deleted { .. } => false,
        }
    }

    fn counts_known(&self) -> bool {
        match &self.kind {
            Kind::Existing { last, .. } => last.is_some(),
            Kind::New { .. } | Kind::Deleted { .. } => true,
        }
    }

    /// A pending new file's or deletion's precondition checked against the
    /// file as `set` finds it now: one broken goes stale, for good. What the
    /// check found; `None` for hunks and a decided or stale change.
    fn recheck(&mut self, set: &mut impl BufferSet) -> Option<PreconditionCheck> {
        let precondition = match &self.kind {
            Kind::New {
                state: NewState::Pending,
                ..
            } => FilePrecondition::Absent,
            Kind::Deleted {
                expected,
                state: DeletedState::Pending,
            } => FilePrecondition::Text(expected.as_str().into()),
            _ => return None,
        };
        let check = set.file_now(&self.path).check(&precondition);
        if check == PreconditionCheck::Stale {
            match &mut self.kind {
                Kind::New { state, .. } => *state = NewState::Stale,
                Kind::Deleted { state, .. } => *state = DeletedState::Stale,
                Kind::Existing { .. } => {}
            }
        }
        Some(check)
    }

    /// Its counts, a new file or deletion one hunk, its precondition
    /// checked again while it is pending ([`File::recheck`]).
    fn counts(&mut self, set: &mut impl BufferSet) -> Counts {
        self.recheck(set);
        let one = |field: fn(&mut Counts) -> &mut usize| {
            let mut counts = Counts {
                hunks: 1,
                ..Counts::default()
            };
            *field(&mut counts) = 1;
            counts
        };
        match &mut self.kind {
            Kind::New { state, .. } => one(match state {
                NewState::Pending => |c| &mut c.pending,
                NewState::Stale => |c| &mut c.stale,
                NewState::Accepted { .. } => |c| &mut c.accepted,
                NewState::Rejected => |c| &mut c.rejected,
            }),
            Kind::Deleted { state, .. } => one(match state {
                DeletedState::Pending => |c| &mut c.pending,
                DeletedState::Stale => |c| &mut c.stale,
                DeletedState::Accepted { .. } => |c| &mut c.accepted,
                DeletedState::Rejected => |c| &mut c.rejected,
            }),
            Kind::Existing {
                buffer,
                proposal,
                last,
                ..
            } => {
                if let Some(buf) = set.buffer_mut(*buffer) {
                    *last = Some(count(&proposal.borrow().hunks(buf.current())));
                }
                last.unwrap_or_default()
            }
        }
    }

    fn accept(&mut self, set: &mut impl BufferSet) -> Result<Vec<TransactionId>, ChangesetError> {
        let conflict = ChangesetError::Conflict {
            path: self.path.clone(),
        };
        // A path made meanwhile (add/add) or a file edited since
        // (delete/modify) is stale: nothing is applied.
        let check = self.recheck(set);
        if check == Some(PreconditionCheck::Stale) {
            return Err(conflict);
        }
        match &mut self.kind {
            Kind::Deleted { state, .. } => match *state {
                DeletedState::Pending => {
                    // Deleted by the user already: the accept changes nothing.
                    let removed = check != Some(PreconditionCheck::AlreadyDone);
                    if removed && !set.delete(&self.path) {
                        return Err(conflict);
                    }
                    *state = DeletedState::Accepted { removed };
                    Ok(Vec::new())
                }
                DeletedState::Stale => Err(conflict),
                DeletedState::Accepted { .. } | DeletedState::Rejected => Ok(Vec::new()),
            },
            Kind::New { text, state } => match *state {
                NewState::Stale => Err(conflict),
                NewState::Pending => {
                    let id = set.create(&self.path, text).ok_or(conflict)?;
                    let buf = set.buffer_mut(id).ok_or(conflict_for(&self.path))?;
                    *state = NewState::Accepted {
                        buffer: id,
                        version: Some(buf.version()),
                    };
                    Ok(Vec::new())
                }
                NewState::Accepted { buffer, .. } => {
                    if set.buffer_mut(buffer).is_none() {
                        return Err(conflict_for(&self.path));
                    }
                    Ok(Vec::new())
                }
                NewState::Rejected => Ok(Vec::new()),
            },
            Kind::Existing {
                buffer,
                proposal,
                checkpoint,
                last,
            } => {
                let buf = set.buffer_mut(*buffer).ok_or(conflict)?;
                let mut proposal = proposal.borrow_mut();
                if proposal
                    .hunks(buf.current())
                    .iter()
                    .any(|hunk| hunk.status == HunkStatus::Stale)
                {
                    *last = Some(count(&proposal.hunks(buf.current())));
                    return Err(conflict_for(&self.path));
                }
                let prep = prepare(checkpoint, &proposal, buf);
                let before = proposal.status_count(HunkStatus::Accepted);
                let (id, _) = proposal.accept_all_as(buf, Origin::User);
                let ids: Vec<_> = id.into_iter().collect();
                let accepted = proposal.status_count(HunkStatus::Accepted) > before;
                *last = Some(count(&proposal.hunks(buf.current())));
                commit(checkpoint, prep, buf, &ids, accepted);
                Ok(ids)
            }
        }
    }

    fn reject(&mut self, set: &mut impl BufferSet) -> Result<(), ChangesetError> {
        match &mut self.kind {
            Kind::Deleted { state, .. } => {
                if matches!(state, DeletedState::Pending | DeletedState::Stale) {
                    *state = DeletedState::Rejected;
                }
                Ok(())
            }
            Kind::New { state, .. } => match *state {
                NewState::Pending | NewState::Stale => {
                    *state = NewState::Rejected;
                    Ok(())
                }
                NewState::Accepted { buffer, .. } if set.buffer_mut(buffer).is_none() => {
                    Err(conflict_for(&self.path))
                }
                _ => Ok(()),
            },
            Kind::Existing {
                buffer,
                proposal,
                last,
                ..
            } => {
                let buf = set
                    .buffer_mut(*buffer)
                    .ok_or_else(|| conflict_for(&self.path))?;
                let mut proposal = proposal.borrow_mut();
                for hunk in proposal.hunks(buf.current()) {
                    if matches!(hunk.status, HunkStatus::Pending | HunkStatus::Stale) {
                        let _ = proposal.reject(hunk.id);
                    }
                }
                *last = Some(count(&proposal.hunks(buf.current())));
                Ok(())
            }
        }
    }
}

fn conflict_for(path: &Path) -> ChangesetError {
    ChangesetError::Conflict {
        path: path.to_path_buf(),
    }
}

/// The counts as the proposal last recorded them, without a snapshot.
fn stored_counts(proposal: &ProposedChange) -> Counts {
    Counts {
        hunks: proposal.hunk_count(),
        pending: proposal.status_count(HunkStatus::Pending),
        accepted: proposal.status_count(HunkStatus::Accepted),
        rejected: proposal.status_count(HunkStatus::Rejected),
        stale: proposal.status_count(HunkStatus::Stale),
    }
}

fn count(hunks: &[fe_buffer::HunkView]) -> Counts {
    let mut counts = Counts {
        hunks: hunks.len(),
        ..Counts::default()
    };
    for hunk in hunks {
        match hunk.status {
            HunkStatus::Pending => counts.pending += 1,
            HunkStatus::Accepted => counts.accepted += 1,
            HunkStatus::Rejected => counts.rejected += 1,
            HunkStatus::Stale => counts.stale += 1,
        }
    }
    counts
}

/// One hunk to make again on a buffer ([`remake`]): where it is in the
/// text now, if it is placed, its texts and its status. A placed pending
/// hunk holds its old text there; an accepted one is where its new text
/// landed, or what the user made of it.
struct Row {
    at: Option<Range<usize>>,
    old_text: Arc<str>,
    new_text: Arc<str>,
    status: HunkStatus,
}

/// A proposal made again ([`remake`]).
struct Remade {
    proposal: ProposedChange,
    /// The text before its accepts: the text now with each accepted hunk's
    /// old text back in place of its new. `None` if an accepted hunk's new
    /// text isn't where it landed any more.
    before: Option<String>,
}

/// Makes `rows` (in text order, the placed pending ones not overlapping)
/// again as one proposal on `current`'s buffer, under `origin`, with their decisions
/// ([`ProposedChange::from_restored`]), and never edits the buffer, so
/// every other proposal on it stays as it is.
fn remake(
    current: &BufferSnapshot,
    rows: Vec<Row>,
    origin: Origin,
) -> Result<Remade, DetachedMismatch> {
    let now = current.text().to_string();
    let mut before = Some(String::new());
    let mut copied = 0;
    for row in rows.iter().filter(|row| row.status == HunkStatus::Accepted) {
        let landed = (row.at.clone()).filter(|at| at.start >= copied);
        match landed {
            Some(at) if now.get(at.clone()) == Some(&*row.new_text) => {
                if let Some(before) = &mut before {
                    before.push_str(&now[copied..at.start]);
                    before.push_str(&row.old_text);
                }
                copied = at.end;
            }
            _ => before = None,
        }
    }
    if let Some(before) = &mut before {
        before.push_str(&now[copied..]);
    }
    let hunks = (rows.into_iter())
        .map(|row| RestoredHunk {
            at: row.at,
            old_text: row.old_text,
            new_text: row.new_text,
            status: row.status,
        })
        .collect();
    let proposal = ProposedChange::from_restored(current, hunks, origin)?;
    Ok(Remade { proposal, before })
}

/// What an accept would add to the checkpoint, made before it and kept only
/// if the accept applied something.
struct Prep {
    fresh: Option<Checkpoint>,
    /// Whether anything edited since the last accept.
    interleaved: bool,
}

fn prepare(checkpoint: &Option<Checkpoint>, proposal: &ProposedChange, buf: &Buffer) -> Prep {
    match checkpoint {
        Some(cp) => Prep {
            fresh: None,
            interleaved: buf.version() != cp.after,
        },
        None => {
            let mut edits: Vec<(Range<usize>, Arc<str>)> = Vec::new();
            for hunk in proposal.hunks(buf.current()) {
                // Stale and rejected hunks are kept: after the restore they
                // are pending again.
                if hunk.status == HunkStatus::Accepted {
                    continue;
                }
                // User edits can merge two insertion points into one offset;
                // `from_edits` takes those as one insertion, in text order.
                match edits.last_mut() {
                    Some((range, text)) if range.start == range.end && *range == hunk.range => {
                        *text = format!("{text}{}", hunk.new_text).into();
                    }
                    _ => edits.push((hunk.range, hunk.new_text)),
                }
            }
            Prep {
                fresh: Some(Checkpoint {
                    text: buf.text().to_string(),
                    edits,
                    transactions: Vec::new(),
                    after: buf.version(),
                    interleaved: false,
                    foreign: false,
                }),
                interleaved: false,
            }
        }
    }
}

/// Records an accept that applied `ids`, or that accepted hunks changing
/// nothing (`accepted`); nothing if it accepted nothing.
fn commit(
    checkpoint: &mut Option<Checkpoint>,
    prep: Prep,
    buf: &Buffer,
    ids: &[TransactionId],
    accepted: bool,
) {
    if ids.is_empty() && !accepted {
        return;
    }
    if checkpoint.is_none() {
        *checkpoint = prep.fresh;
    }
    if let Some(cp) = checkpoint {
        cp.interleaved |= prep.interleaved;
        cp.transactions.extend_from_slice(ids);
        cp.after = buf.version();
    }
}

/// The text of `buf` with the accepted `hunks` put back as they were, or
/// `None` if one's new text is not where it landed.
fn without_accepted(buf: &Buffer, hunks: &[fe_buffer::HunkView]) -> Option<String> {
    let text = buf.text().to_string();
    let mut out = String::new();
    let mut at = 0;
    for hunk in hunks
        .iter()
        .filter(|hunk| hunk.status == HunkStatus::Accepted)
    {
        let range = hunk.range.clone();
        if range.start < at || text.get(range.clone()) != Some(&*hunk.new_text) {
            return None;
        }
        out.push_str(&text[at..range.start]);
        out.push_str(&hunk.old_text);
        at = range.end;
    }
    out.push_str(&text[at..]);
    Some(out)
}
