//! Worktree lanes (docs/designs/agent-lanes.md § Worktree lanes): a lane
//! whose agent writes its own git worktree, reviewed as frozen revisions.
//!
//! - **The worktree** is made and cleared by the root's lanes' owner
//!   ([`LaneWorktree::make`], [`LaneWorktree::clear`]):
//!   `git worktree add --detach <state_dir>/lanes/<layout key>/<n> HEAD`,
//!   only for a trusted folder, whose git runs under its grant.
//! - **Revisions.** A turn's end (an External lane's host signalling it, as
//!   an ACP `session/prompt` response will; a terminal exiting; Review lane;
//!   once on restore) freezes the worktree's whole state as revision `k` on
//!   `refs/tenmoku/lanes/<layout key>/<n>/r<k>` ([`LaneWorktree::freeze`]),
//!   unless it is the newest revision's tree still. Clearing the lane
//!   deletes the refs under its own root's key and number, and no others.
//! - **Each revision is reviewed against the one before**: `r<k-1>`→`r<k>`
//!   (`r0` is the commit the worktree was made at) is projected onto the
//!   user's buffers with [`lane_project`] into a turn [`Changeset`]
//!   ([`LaneWorktree::project`]), new files and deletions with their
//!   preconditions, set as the lane's turn through
//!   [`LaneStore::set_changeset`].
//! - **The decision ledger**, `<lane>.ledger.json`, records per revision
//!   and file each hunk's range in `r<k-1>`, its texts and its decision,
//!   read from the turn's proposals as the lane is counted
//!   ([`LaneWorktree::observe`]). Rebuilding a revision's projection (after
//!   a restart) applies it: accepted hunks are part of the text the rest is
//!   placed against, so they are never shown again as a conflict, and
//!   rejected ones are left out, so they never come back. A change stale
//!   once comes back stale; a file the user renamed is followed there. A
//!   revision whose hunks are all decided is done, and is not rebuilt.
//! - **In the background** ([`Jobs`]): a lane's freezes run one at a time,
//!   and each completion (a worktree made, a revision frozen, a tree
//!   checked) lands only if its lane and root still await it. A cleared
//!   lane's worktree and refs stay in the record until they are removed,
//!   and so does a worktree being made, written there before git starts,
//!   until it is its lane's or removed.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use fe_buffer::{BufferId, HunkStatus, Origin, ProposedChange};
use fe_editor::{
    BufferSet, Changeset,
    changeset::FileNow,
    lane::{Backing, LaneId, LaneKind, LaneState, TreeId},
    lane_project,
};
use fe_git::{ChangeKind, GitError, Grant, RefNamespace, Repo};
use gpui::{AppContext as _, Context, Task, Window};
use serde::{Deserialize, Serialize};

use crate::{
    Workbench,
    ai_changes_buffers::{Made, with_editors},
    lane_record::{RecordError, RecordWorker, Refused},
    lanes::LaneStore,
};

/// A lane's decision ledger: `<lane>.ledger.json`.
pub(crate) const LEDGER: &str = ".ledger.json";

/// The refs lane `lane` of the root whose layout key is `key` keeps its
/// revisions under: `refs/tenmoku/lanes/<key>/<n>`.
pub(crate) fn namespace(key: &str, lane: LaneId) -> Option<RefNamespace> {
    RefNamespace::new(&format!("refs/tenmoku/lanes/{key}/{}", lane.get()))
}

/// The turn id of the projection of lane `lane`'s revision `k`.
pub(crate) fn turn_id(lane: LaneId, k: u32) -> String {
    format!("lane-{}-r{k}", lane.get())
}

/// The revision a turn of lane `lane` projects, from its id.
fn revision_of(lane: LaneId, turn: &str) -> Option<u32> {
    let rest = turn.strip_prefix(&format!("lane-{}-r", lane.get()))?;
    rest.parse().ok()
}

/// A worktree lane's worktree and its revisions, as `lanes.json` keeps
/// them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WorktreeRefs {
    /// The worktree's root.
    pub(crate) path: PathBuf,
    /// `r0`: the commit it was made at, a full hex id.
    pub(crate) base: String,
    /// Where its revisions' refs are.
    pub(crate) namespace: String,
    /// Its frozen revisions, `r1` first.
    pub(crate) revisions: Vec<FrozenRevision>,
}

/// What freezing a worktree found: a new revision, or the tree of the
/// newest (the base's, before any) still.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Freeze {
    Unchanged { tree: String },
    Frozen(FrozenRevision),
}

/// A frozen revision: `r<k>`'s commit and tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FrozenRevision {
    pub(crate) k: u32,
    pub(crate) commit: String,
    pub(crate) tree: String,
}

/// The decision ledger: each revision's files and what was decided of
/// them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Ledger {
    pub(crate) revisions: BTreeMap<u32, Vec<LedgerFile>>,
}

/// One file of a revision: its path in the revision's tree, where its
/// projection is in the user's (`dest`, once their editor renamed it or
/// saved it as another), and its change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LedgerFile {
    pub(crate) path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dest: Option<PathBuf>,
    pub(crate) change: LedgerChange,
}

impl LedgerFile {
    /// The user's file its projection is on.
    fn user_path(&self) -> &Path {
        self.dest.as_deref().unwrap_or(&self.path)
    }
}

/// A file's change, its decisions, and whether it went stale: staleness
/// is kept apart from the decision, and a change stale once is restored
/// stale, for good, whatever the user's file does later.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum LedgerChange {
    /// The row diff of `r<k-1>`→`r<k>`, in text order.
    Hunks { hunks: Vec<LedgerHunk> },
    /// A file the revision made.
    New {
        decision: Decision,
        #[serde(default, skip_serializing_if = "is_false")]
        stale: bool,
    },
    /// A file the revision deleted.
    Deleted {
        decision: Decision,
        #[serde(default, skip_serializing_if = "is_false")]
        stale: bool,
    },
}

/// One hunk: its range in `r<k-1>`'s text (line endings as a buffer holds
/// them), its texts, its decision, and whether it went stale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LedgerHunk {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) old_text: String,
    pub(crate) new_text: String,
    pub(crate) decision: Decision,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) stale: bool,
}

fn is_false(flag: &bool) -> bool {
    !*flag
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Decision {
    Pending,
    Accepted,
    Rejected,
}

impl Decision {
    fn of(status: HunkStatus) -> Self {
        match status {
            HunkStatus::Accepted => Decision::Accepted,
            HunkStatus::Rejected => Decision::Rejected,
            HunkStatus::Pending | HunkStatus::Stale => Decision::Pending,
        }
    }
}

impl Ledger {
    /// Its undecided hunks, a new file or deletion one.
    pub(crate) fn undecided(&self) -> usize {
        (self.revisions.values().flatten())
            .map(|file| match &file.change {
                LedgerChange::Hunks { hunks } => (hunks.iter())
                    .filter(|hunk| hunk.decision == Decision::Pending)
                    .count(),
                change => usize::from(change.undecided()),
            })
            .sum()
    }
}

impl LedgerChange {
    fn undecided(&self) -> bool {
        match self {
            LedgerChange::Hunks { hunks } => {
                (hunks.iter()).any(|hunk| hunk.decision == Decision::Pending)
            }
            LedgerChange::New { decision, .. } | LedgerChange::Deleted { decision, .. } => {
                *decision == Decision::Pending
            }
        }
    }
}

/// A file a revision changed: its path in the user's tree, its text in
/// `r<k-1>` and in `r<k>` (`None`: no file there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RevisionFile {
    pub(crate) path: PathBuf,
    pub(crate) prev: Option<String>,
    pub(crate) rev: Option<String>,
}

/// A worktree lane's worktree, revisions and ledger.
#[derive(Clone, Debug)]
pub(crate) struct LaneWorktree {
    pub(crate) lane: LaneId,
    pub(crate) refs: WorktreeRefs,
    pub(crate) ledger: Ledger,
    /// Per revision and file (its path in the revision) whose hunks a
    /// turn shows, how: what [`LaneWorktree::observe`] reads their
    /// decisions from.
    projected: Vec<(u32, PathBuf, Shown)>,
}

/// How a turn shows a file's undecided hunks.
#[derive(Clone, Debug)]
enum Shown {
    /// On the user's buffer: the proposal (followed through a rename by
    /// itself, not its path), and for each of its hunks in order, the
    /// ledger hunk it is.
    Hunks {
        proposal: Rc<RefCell<ProposedChange>>,
        hunks: Vec<Option<usize>>,
    },
    /// The user's file gone or unreadable: the lane's text as a new file,
    /// standing for the ledger hunks `hunks`. `base` and `lane` are kept
    /// to place them once the file is there again.
    Whole {
        hunks: Vec<usize>,
        base: String,
        lane: String,
    },
}

/// The repository at `path`, its git run under `grant`.
fn repo_at(path: &Path, grant: &Grant) -> Result<Repo, GitError> {
    Repo::discover_with(path, grant)?.ok_or_else(|| GitError::OutsideWorktree(path.to_owned()))
}

/// `text` with each of `hunks` (ranges of it, in order, not overlapping)
/// replaced by its new text; `None` if a range isn't one of it, or its old
/// text isn't there (a ledger not of this text).
fn apply<'a>(text: &str, hunks: impl Iterator<Item = &'a LedgerHunk>) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for hunk in hunks {
        out.push_str(text.get(at..hunk.start)?);
        if text.get(hunk.start..hunk.end)? != hunk.old_text {
            return None;
        }
        out.push_str(&hunk.new_text);
        at = hunk.end;
    }
    out.push_str(&text[at..]);
    Some(out)
}

/// Whether `a` and `b` name one path, `b` perhaps gone: compared with
/// their parents resolved, as git records a worktree's path resolved.
fn same_path(a: &Path, b: &Path) -> bool {
    let resolved = |path: &Path| match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            dunce::canonicalize(parent).map_or_else(|_| path.to_owned(), |dir| dir.join(name))
        }
        _ => path.to_owned(),
    };
    a == b || resolved(a) == resolved(b)
}

impl LaneWorktree {
    /// A lane restored from the record, or just made: its refs and ledger.
    pub(crate) fn restored(lane: LaneId, refs: WorktreeRefs, ledger: Ledger) -> Self {
        LaneWorktree {
            lane,
            refs,
            ledger,
            projected: Vec::new(),
        }
    }

    /// Makes lane `lane`'s worktree in `dir` (its root's record directory),
    /// at `<dir>/<n>`, detached at `repo`'s HEAD, its revisions under the
    /// root's layout key `key`. Blocks until git exits.
    pub(crate) fn make(
        repo: &Repo,
        dir: &Path,
        key: &str,
        lane: LaneId,
    ) -> Result<WorktreeRefs, GitError> {
        let namespace =
            namespace(key, lane).ok_or_else(|| GitError::Gix(format!("lanes/{key}")))?;
        let base = repo
            .head_id()
            .ok_or_else(|| GitError::Gix("HEAD".to_owned()))?;
        let path = dir.join(lane.get().to_string());
        repo.add_worktree_detached(&path, &base)?;
        Ok(WorktreeRefs {
            path,
            base,
            namespace: namespace.as_str().to_owned(),
            revisions: Vec::new(),
        })
    }

    /// Removes the worktree and its revisions' refs, and nothing else:
    /// refs under another root's key or another lane's number stay. A
    /// worktree whose directory is gone loses its admin files; one git no
    /// longer lists either is passed over (cleared before). One git still
    /// lists (locked, say) is an error. Both are tried; the first error is
    /// returned. Blocks until git exits.
    pub(crate) fn clear(refs: &WorktreeRefs, repo: &Repo) -> Result<(), GitError> {
        let removed = match repo.remove_worktree(&refs.path, true) {
            Err(error) if !refs.path.exists() => match repo.worktrees() {
                Ok(listed)
                    if !listed
                        .iter()
                        .any(|known| same_path(&known.path, &refs.path)) =>
                {
                    Ok(())
                }
                Ok(_) => Err(error),
                Err(listing) => Err(listing),
            },
            removed => removed,
        };
        let deleted = match RefNamespace::new(&refs.namespace) {
            Some(namespace) => repo.delete_namespace(&namespace).map(drop),
            None => Ok(()),
        };
        removed.and(deleted)
    }

    /// The commit revision `k` is reviewed against: `r<k-1>`, `r0` the
    /// base.
    fn before(refs: &WorktreeRefs, k: u32) -> Option<&str> {
        if k <= 1 {
            return Some(&refs.base);
        }
        (refs.revisions.iter())
            .find(|revision| revision.k == k - 1)
            .map(|revision| revision.commit.as_str())
    }

    /// Freezes the worktree in `refs` as the next revision, on the newest
    /// one's commit, unless its tree is still the newest's (the base's
    /// before any). Blocks until git exits.
    pub(crate) fn freeze(refs: &WorktreeRefs, grant: &Grant) -> Result<Freeze, GitError> {
        let worktree = repo_at(&refs.path, grant)?;
        let newest = refs.revisions.last();
        let tree = worktree.worktree_tree()?;
        let newest_tree = match newest {
            Some(revision) => revision.tree.clone(),
            None => worktree.tree_id(&refs.base)?,
        };
        if tree == newest_tree {
            return Ok(Freeze::Unchanged { tree });
        }
        let namespace = (RefNamespace::new(&refs.namespace))
            .ok_or_else(|| GitError::Gix(refs.namespace.clone()))?;
        let k = newest.map_or(1, |revision| revision.k + 1);
        let parent = newest.map_or(refs.base.as_str(), |revision| revision.commit.as_str());
        let frozen = worktree.freeze(&namespace, k, Some(parent), &format!("r{k}"))?;
        Ok(Freeze::Frozen(FrozenRevision {
            k,
            commit: frozen.commit,
            tree: frozen.tree,
        }))
    }

    /// The live worktree's tree, for the check that starts the next turn.
    /// Blocks until git exits.
    pub(crate) fn live_tree(refs: &WorktreeRefs, grant: &Grant) -> Result<String, GitError> {
        repo_at(&refs.path, grant)?.worktree_tree()
    }

    /// The files revision `k` changed since `r<k-1>`, with their texts,
    /// read through `repo`, the user's (refs are shared by every worktree
    /// of a repository), as paths in its tree. A binary file either side
    /// is left out. Blocks until git exits.
    pub(crate) fn revision_files(
        refs: &WorktreeRefs,
        repo: &Repo,
        k: u32,
    ) -> Result<Vec<RevisionFile>, GitError> {
        let missing = || GitError::Gix(format!("r{k}"));
        let before = Self::before(refs, k).ok_or_else(missing)?;
        let after = (refs.revisions.iter())
            .find(|revision| revision.k == k)
            .ok_or_else(missing)?;
        let mut files = Vec::new();
        for file in repo.changed_files(before, &after.commit)? {
            let prev = match file.kind {
                ChangeKind::Added => None,
                _ => Some(repo.text_at(before, &file.path)?),
            };
            let rev = match file.kind {
                ChangeKind::Deleted => None,
                _ => Some(repo.text_at(&after.commit, &file.path)?),
            };
            // `Some(None)`: a binary text, which isn't reviewed here.
            if prev.as_ref().is_some_and(Option::is_none)
                || rev.as_ref().is_some_and(Option::is_none)
            {
                continue;
            }
            files.push(RevisionFile {
                path: file.path,
                prev: prev.flatten(),
                rev: rev.flatten(),
            });
        }
        Ok(files)
    }

    /// Takes revision `revision` (frozen just now) as the newest.
    pub(crate) fn push(&mut self, revision: FrozenRevision) {
        self.refs.revisions.retain(|held| held.k != revision.k);
        self.refs.revisions.push(revision);
    }

    /// The revisions with hunks undecided, oldest first: what a restart
    /// rebuilds.
    pub(crate) fn undecided(&self) -> Vec<u32> {
        (self.ledger.revisions.iter())
            .filter(|(_, files)| files.iter().any(|file| file.change.undecided()))
            .map(|(k, _)| *k)
            .collect()
    }

    /// Revision `k` projected onto the user's files as `set` holds them,
    /// as a turn under `origin`: `files` are its changes since `r<k-1>`
    /// ([`LaneWorktree::revision_files`]). The first time, every hunk is in
    /// the ledger, undecided. Each file's undecided hunks are placed by
    /// [`lane_project::project`] against the user's text, with the hunks
    /// accepted already applied to `r<k-1>` and the rejected ones left out
    /// of `r<k>`, those stale once stale again; a new file and a deletion
    /// come with their preconditions. A file whose buffer can't be had
    /// (the user deleted it) is shown whole, as a new file of the lane's
    /// text, so its hunks are still counted and can be decided.
    pub(crate) fn project(
        &mut self,
        k: u32,
        files: &[RevisionFile],
        set: &mut impl BufferSet,
        origin: Origin,
    ) -> Changeset {
        let ledger = (self.ledger.revisions.entry(k)).or_insert_with(|| {
            (files.iter())
                .filter_map(|file| {
                    let change = match (&file.prev, &file.rev) {
                        (Some(prev), Some(rev)) => LedgerChange::Hunks {
                            hunks: ledger_hunks(&lane_project::lf(prev), &lane_project::lf(rev)),
                        },
                        (None, Some(_)) => LedgerChange::New {
                            decision: Decision::Pending,
                            stale: false,
                        },
                        (Some(_), None) => LedgerChange::Deleted {
                            decision: Decision::Pending,
                            stale: false,
                        },
                        (None, None) => return None,
                    };
                    Some(LedgerFile {
                        path: file.path.clone(),
                        dest: None,
                        change,
                    })
                })
                .collect()
        });
        let mut changeset = Changeset::new(turn_id(self.lane, k), origin.clone());
        self.projected.retain(|(held, ..)| *held != k);
        for entry in ledger.iter() {
            if !entry.change.undecided() {
                continue;
            }
            let Some(file) = files.iter().find(|file| file.path == entry.path) else {
                continue;
            };
            let path = entry.user_path();
            match (&entry.change, &file.prev, &file.rev) {
                (LedgerChange::New { stale, .. }, _, Some(text)) => {
                    changeset.add_new_file(path, text.as_str());
                    if *stale {
                        changeset.set_stale(path);
                    }
                }
                (LedgerChange::Deleted { stale, .. }, Some(text), _) => {
                    changeset.add_deleted_file(path, text.as_str());
                    if *stale {
                        changeset.set_stale(path);
                    }
                }
                (LedgerChange::Hunks { hunks }, Some(prev), Some(_)) => {
                    let Some((base, lane)) = texts(&lane_project::lf(prev), hunks) else {
                        log::warn!("lane {}: r{k}'s ledger isn't of its text", self.lane.get());
                        continue;
                    };
                    let shown = match place(hunks, &base, &lane, path, set, &origin) {
                        Some((buffer, proposal, shown)) => {
                            changeset.add_file_seen(set, path, buffer, proposal.clone());
                            Shown::Hunks {
                                proposal,
                                hunks: shown,
                            }
                        }
                        // The user's file is gone: the lane's text is shown
                        // as a new file, stale, so it can only be rejected.
                        // Accepted, it would carry the revisions before
                        // this one, rejected hunks among them, and hunks
                        // stale for good.
                        None => {
                            changeset.add_new_file(path, lane.as_str());
                            changeset.set_stale(path);
                            Shown::Whole {
                                hunks: undecided_hunks(hunks),
                                base,
                                lane,
                            }
                        }
                    };
                    self.projected.push((k, entry.path.clone(), shown));
                }
                _ => {}
            }
        }
        changeset
    }

    /// Reads into the ledger what has been decided in `changeset`, a turn
    /// [`LaneWorktree::project`] made, as `set` holds its files: each hunk
    /// as its proposal has it (a reverted one undecided again, one stale
    /// once stale for good), wherever the proposal's file is now; a new
    /// file, a deletion and a file shown whole as their counts have them,
    /// the last only rejected or not (it is stale). A file shown whole whose
    /// user's file is back is placed on it now, still undecided. A file
    /// whose buffer is gone is left as last read.
    pub(crate) fn observe(&mut self, changeset: &mut Changeset, set: &mut impl BufferSet) {
        let Some(k) = revision_of(self.lane, changeset.turn_id()) else {
            return;
        };
        let Some(ledger) = self.ledger.revisions.get_mut(&k) else {
            return;
        };
        let entries = changeset.files(set);
        let proposals: Vec<(PathBuf, Rc<RefCell<ProposedChange>>)> = (changeset.proposals())
            .map(|(path, _, proposal)| (path.to_owned(), proposal.clone()))
            .collect();
        let origin = changeset.origin().clone();
        for (_, path, how) in self.projected.iter_mut().filter(|(held, ..)| *held == k) {
            let Some(file) = ledger.iter_mut().find(|file| file.path == *path) else {
                continue;
            };
            let LedgerChange::Hunks { hunks } = &mut file.change else {
                continue;
            };
            let mut placed_now = None;
            match how {
                Shown::Hunks {
                    proposal,
                    hunks: shown,
                } => {
                    let renamed = (proposals.iter())
                        .find(|(_, held)| Rc::ptr_eq(held, proposal))
                        .map(|(now, _)| now);
                    if let Some(now) = renamed {
                        file.dest = (*now != file.path).then(|| now.clone());
                    }
                    let buffer = proposal.borrow().buffer();
                    let Some(buf) = set.buffer_mut(buffer) else {
                        continue;
                    };
                    let views = proposal.borrow().hunks(buf.current());
                    for (ix, view) in shown.iter().zip(&views) {
                        if let Some(hunk) = ix.and_then(|ix| hunks.get_mut(ix)) {
                            hunk.decision = Decision::of(view.status);
                            hunk.stale |= view.status == HunkStatus::Stale;
                        }
                    }
                }
                Shown::Whole {
                    hunks: shown,
                    base,
                    lane,
                } => {
                    let user = file.dest.clone().unwrap_or_else(|| file.path.clone());
                    let Some(entry) = entries.iter().find(|entry| entry.path == user) else {
                        continue;
                    };
                    // Stale from the start, it is only ever rejected: its
                    // staleness is the file's absence, not its hunks'.
                    if entry.counts.rejected > 0 {
                        for ix in shown.iter() {
                            if let Some(hunk) = hunks.get_mut(*ix) {
                                hunk.decision = Decision::Rejected;
                            }
                        }
                        continue;
                    }
                    if set.file_now(&user) == FileNow::Absent {
                        continue;
                    }
                    let Some((buffer, proposal, placed)) =
                        place(hunks, base, lane, &user, set, &origin)
                    else {
                        continue;
                    };
                    if changeset.remove_undecided(&user) {
                        changeset.add_file_seen(set, &user, buffer, proposal.clone());
                        placed_now = Some(Shown::Hunks {
                            proposal,
                            hunks: placed,
                        });
                    }
                }
            }
            if let Some(placed) = placed_now {
                *how = placed;
            }
        }
        for entry in &entries {
            let Some(file) = ledger
                .iter_mut()
                .find(|file| file.user_path() == entry.path)
            else {
                continue;
            };
            if let LedgerChange::New { decision, stale }
            | LedgerChange::Deleted { decision, stale } = &mut file.change
            {
                *decision = whole(&entry.counts);
                *stale |= entry.counts.stale > 0;
            }
        }
    }
}

/// A whole-file change's decision as its counts have it.
fn whole(counts: &fe_editor::Counts) -> Decision {
    match (counts.accepted, counts.rejected) {
        (0, 0) => Decision::Pending,
        (0, _) => Decision::Rejected,
        _ => Decision::Accepted,
    }
}

/// The undecided hunks' indexes.
fn undecided_hunks(hunks: &[LedgerHunk]) -> Vec<usize> {
    (hunks.iter().enumerate())
        .filter(|(_, hunk)| hunk.decision == Decision::Pending)
        .map(|(ix, _)| ix)
        .collect()
}

/// The texts a file's undecided hunks are projected between, from `prev`
/// (LF): the accepted ones applied, and the rejected ones left out.
fn texts(prev: &str, hunks: &[LedgerHunk]) -> Option<(String, String)> {
    let decided = |decision| hunks.iter().filter(move |hunk| hunk.decision == decision);
    let base = apply(prev, decided(Decision::Accepted))?;
    let lane = apply(
        prev,
        (hunks.iter()).filter(|hunk| hunk.decision != Decision::Rejected),
    )?;
    Some((base, lane))
}

/// `base`→`lane` placed on the user's file `path` as `set` holds it: its
/// buffer, the proposal, and for each of its hunks the ledger hunk of
/// `hunks` it is, a hunk stale once stale again. `None` if the file's
/// buffer can't be had.
#[allow(clippy::type_complexity)]
fn place(
    hunks: &[LedgerHunk],
    base: &str,
    lane: &str,
    path: &Path,
    set: &mut impl BufferSet,
    origin: &Origin,
) -> Option<(BufferId, Rc<RefCell<ProposedChange>>, Vec<Option<usize>>)> {
    let buffer = set.load(path)?;
    let current = set.buffer_mut(buffer)?.snapshot();
    // Each undecided hunk's range in `base`: after the accepted ones
    // before it.
    let mut shift = 0isize;
    let mut in_base = Vec::new();
    for (ix, hunk) in hunks.iter().enumerate() {
        match hunk.decision {
            Decision::Accepted => {
                shift += hunk.new_text.len() as isize - hunk.old_text.len() as isize;
            }
            Decision::Pending => {
                let start = hunk.start.checked_add_signed(shift);
                let end = hunk.end.checked_add_signed(shift);
                if let (Some(start), Some(end)) = (start, end) {
                    in_base.push((ix, start..end));
                }
            }
            Decision::Rejected => {}
        }
    }
    let mut shown = Vec::new();
    let mut detached = Vec::new();
    for placed in lane_project::project(base, lane, &current.text().to_string()) {
        let ix = (in_base.iter())
            .find(|(_, range)| *range == placed.base)
            .map(|(ix, _)| *ix);
        let mut hunk = placed.hunk;
        if ix.is_some_and(|ix| hunks[ix].stale) {
            hunk.at = None;
            hunk.stale = true;
        }
        shown.push(ix);
        detached.push(hunk);
    }
    let proposal = ProposedChange::from_detached(&current, detached, origin.clone())
        .inspect_err(|error| log::warn!("lanes: {}: {error:?}", path.display()))
        .ok()?;
    Some((buffer, Rc::new(RefCell::new(proposal)), shown))
}

/// The ledger hunks of `prev`→`rev` (both LF): their ranges in `prev`.
fn ledger_hunks(prev: &str, rev: &str) -> Vec<LedgerHunk> {
    (lane_project::project(prev, rev, prev).into_iter())
        .map(|projected| LedgerHunk {
            start: projected.base.start,
            end: projected.base.end,
            old_text: projected.hunk.old_text.to_string(),
            new_text: projected.hunk.new_text.to_string(),
            decision: Decision::Pending,
            stale: false,
        })
        .collect()
}

/// What freezing a lane's worktree in the background found: the tree it
/// still is, or the revision frozen and its files.
enum Frozen {
    Unchanged(TreeId),
    Revision(FrozenRevision, Vec<RevisionFile>),
}

/// Freezes `refs`' worktree and reads the new revision's files through the
/// repository holding `root`, its git run under `grant`.
fn freeze_and_read(refs: WorktreeRefs, root: &Path, grant: &Grant) -> Result<Frozen, GitError> {
    let revision = match LaneWorktree::freeze(&refs, grant)? {
        Freeze::Unchanged { tree } => return Ok(Frozen::Unchanged(TreeId(tree.into()))),
        Freeze::Frozen(revision) => revision,
    };
    let mut refs = refs;
    refs.revisions.push(revision.clone());
    let files = LaneWorktree::revision_files(&refs, &repo_at(root, grant)?, revision.k)?;
    Ok(Frozen::Revision(revision, files))
}

/// A request's ticket: what its completion shows to be the one awaited.
fn ticket() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The worktree lanes' work in the background, as their store tracks it:
/// a completion lands only where, and as what, it was asked for, freezes
/// of a lane run one at a time, and a cleared lane's worktree is kept
/// until it is removed. Each ownership of a root's lanes is a generation
/// of its own: a store reset for another root (or the same one again), or
/// one whose trust went, holds a new one, so what an earlier one asked
/// lands nowhere.
#[derive(Debug)]
pub(crate) struct Jobs {
    /// This ownership's generation: every completion checks it.
    generation: u64,
    /// Lanes whose worktree is being made: the request's ticket, and
    /// whether a turn end came meanwhile, to freeze once it is made.
    making: BTreeMap<LaneId, (u64, bool)>,
    /// Worktrees being frozen, by their refs' namespace: the request's
    /// ticket, and whether another turn end came meanwhile, to freeze
    /// again once this one is in.
    freezing: BTreeMap<String, (u64, bool)>,
    /// Cleared lanes' worktrees and refs, until removed: kept in the
    /// record, so a removal that couldn't run or failed is tried again. A
    /// worktree being made is here too until it is its lane's, so one made
    /// for a request no longer awaited (the root left, the window closed),
    /// or by a git that then failed, is removed by the root's next owner.
    pub(crate) cleared: Vec<WorktreeRefs>,
    /// Those being removed now, by namespace.
    removing: BTreeSet<String>,
}

impl Default for Jobs {
    fn default() -> Self {
        Jobs {
            generation: ticket(),
            making: BTreeMap::new(),
            freezing: BTreeMap::new(),
            cleared: Vec::new(),
            removing: BTreeSet::new(),
        }
    }
}

impl Jobs {
    /// The ownership the store held its root's lanes under is over (trust
    /// went): what was asked under it lands nowhere. The cleared
    /// worktrees stay to remove.
    pub(crate) fn renew(&mut self) {
        let cleared = std::mem::take(&mut self.cleared);
        *self = Jobs {
            cleared,
            ..Jobs::default()
        };
    }

    /// Takes `refs` (a cleared lane's) to remove, once.
    pub(crate) fn clear(&mut self, refs: WorktreeRefs) {
        if self
            .cleared
            .iter()
            .all(|held| held.namespace != refs.namespace)
        {
            self.cleared.push(refs);
        }
    }
}

/// The worktrees being made in this process, by path: one is not removed
/// from when it is asked for until its completion has been taken in,
/// whichever store asked.
static MAKING: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());

/// `path` noted as being made ([`MAKING`]) while this lives.
struct Making(PathBuf);

impl Making {
    fn new(path: PathBuf) -> Self {
        MAKING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(path.clone());
        Making(path)
    }

    fn is(path: &Path) -> bool {
        MAKING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(path)
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        MAKING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// A request to make a lane's worktree: the ownership generation it was
/// asked under, its ticket, and the refs namespace the worktree will have.
#[derive(Debug)]
pub(crate) struct Asked {
    generation: u64,
    ticket: u64,
    namespace: String,
}

/// Why a lane's worktree wasn't made.
#[derive(Debug)]
pub(crate) enum MadeError {
    /// The root's record isn't this window's, the folder isn't trusted,
    /// or the worktree couldn't be written there as to remove.
    Refused,
    /// The lane or the root went while it was being made: it was removed
    /// again.
    Superseded,
    Git(GitError),
}

/// Worktree lanes in the workbench: made, frozen at a turn's end and
/// projected into a turn, restored, cleared, and their next turn started.
impl Workbench {
    /// The root and the grant its git runs under, if the root is trusted.
    fn lane_git(&self, cx: &gpui::App) -> Option<(PathBuf, Grant)> {
        let root = self.lanes.read(cx).claimed_root()?.to_owned();
        Some((root, self.git_trust(cx)?))
    }

    /// Opens a worktree lane as [`Workbench::open_lane`] does, and makes
    /// its worktree as its root's lanes' owner, in the background: the
    /// task gives the worktree's path once it is made. A lane whose
    /// worktree can't be made ends and is cleared (its number stays
    /// spent), as the task says; a turn end asked while it is being made
    /// freezes it once it is.
    pub(crate) fn open_worktree_lane(
        &mut self,
        name: Arc<str>,
        agent: Arc<str>,
        session: Option<Arc<str>>,
        kind: LaneKind,
        cx: &mut Context<Self>,
    ) -> Result<(LaneId, Task<Result<PathBuf, MadeError>>), Refused> {
        let started = SystemTime::now();
        let id = (self.lanes).update(cx, |store, cx| {
            let opened = store.open_lane(name, agent, session, kind, Backing::Worktree, started);
            if opened.is_ok() {
                cx.notify();
            }
            opened
        })?;
        Ok((id, self.make_lane_worktree(id, cx)))
    }

    /// Makes worktree lane `id`'s worktree (see
    /// [`Workbench::open_worktree_lane`]). Refused where the root's record
    /// isn't held (another window's lanes, a folder not trusted).
    fn make_lane_worktree(
        &mut self,
        id: LaneId,
        cx: &mut Context<Self>,
    ) -> Task<Result<PathBuf, MadeError>> {
        let dir = self.lanes.read(cx).record_dir().map(Path::to_owned);
        let (Some(dir), Some((root, grant))) = (dir, self.lane_git(cx)) else {
            self.lane_not_made(id, cx);
            return Task::ready(Err(MadeError::Refused));
        };
        let key = kiln::core::layout::layout_key(&root);
        let Some(namespace) = namespace(&key, id) else {
            self.lane_not_made(id, cx);
            return Task::ready(Err(MadeError::Git(GitError::Gix(format!("lanes/{key}")))));
        };
        let Some(token) = self.lanes.read(cx).record_token() else {
            self.lane_not_made(id, cx);
            return Task::ready(Err(MadeError::Refused));
        };
        // Saved as to remove until it is the lane's: whatever becomes of
        // this request, the root's owner removes what it made.
        let pending = WorktreeRefs {
            path: dir.join(id.get().to_string()),
            base: String::new(),
            namespace: namespace.as_str().to_owned(),
            revisions: Vec::new(),
        };
        let making = Making::new(pending.path.clone());
        let ticket = ticket();
        (self.lanes).update(cx, |store, cx| {
            let jobs = &mut store.worktree_jobs;
            jobs.making.insert(id, (ticket, false));
            jobs.clear(pending);
            cx.notify();
        });
        let asked = Asked {
            generation: self.lanes.read(cx).worktree_jobs.generation,
            ticket,
            namespace: namespace.as_str().to_owned(),
        };
        // Git starts only once that is on disk: a save left to the store's
        // next change is dropped if trust goes first.
        let record = self.lane_record(cx);
        let recorded = RecordWorker::of(cx).persist(token, record);
        cx.spawn(async move |this, cx| {
            let recorded = recorded.await;
            let making = this
                .update(cx, |workbench, cx| {
                    workbench.worktree_recorded(id, &asked, making, recorded, cx)
                })
                .unwrap_or(Err(MadeError::Superseded))?;
            // The guard goes with git's result to where it is taken in: no
            // cleanup runs on the worktree in between.
            let made = cx.background_spawn(async move {
                let made = repo_at(&root, &grant)
                    .and_then(|repo| LaneWorktree::make(&repo, &dir, &key, id));
                (making, made)
            });
            let (making, made) = made.await;
            this.update(cx, |workbench, cx| {
                workbench.worktree_made(id, asked, making, made, cx)
            })
            // The window went: what was made is in the record to remove.
            .unwrap_or(Err(MadeError::Superseded))
        })
    }

    /// Whether lane `id`'s worktree is still awaited for the request
    /// `asked`, under the ownership that asked.
    fn awaits(&self, id: LaneId, asked: &Asked, cx: &gpui::App) -> bool {
        let jobs = &self.lanes.read(cx).worktree_jobs;
        jobs.generation == asked.generation
            && (jobs.making.get(&id)).is_some_and(|(held, _)| *held == asked.ticket)
    }

    /// The write of lane `id`'s worktree as to remove came back as
    /// `recorded`: `making` is handed back if git is to start. Not if it
    /// couldn't be written (the creation is refused, and there is nothing
    /// to remove), nor if it is no longer awaited or the lane went.
    fn worktree_recorded(
        &mut self,
        id: LaneId,
        asked: &Asked,
        making: Making,
        recorded: Result<(), RecordError>,
        cx: &mut Context<Self>,
    ) -> Result<Making, MadeError> {
        let awaited = self.awaits(id, asked, cx);
        if let Err(error) = recorded {
            log::warn!("lane {}: worktree not recorded: {error:?}", id.get());
            self.lanes.update(cx, |store, _| {
                let jobs = &mut store.worktree_jobs;
                jobs.cleared
                    .retain(|held| held.namespace != asked.namespace);
            });
            if awaited {
                self.lanes.update(cx, |store, _| {
                    store.worktree_jobs.making.remove(&id);
                });
                self.lane_not_made(id, cx);
            }
            return Err(MadeError::Refused);
        }
        if !awaited {
            return Err(MadeError::Superseded);
        }
        if self.lanes.read(cx).lane(id).is_none() {
            self.lanes.update(cx, |store, cx| {
                store.worktree_jobs.making.remove(&id);
                cx.notify();
            });
            return Err(MadeError::Superseded);
        }
        Ok(making)
    }

    /// Lane `id`'s worktree made (or not) for the request `asked`: held as
    /// the lane's if the request is still the lane's, under the ownership
    /// that asked. Otherwise, and when git failed (a `post-checkout` hook
    /// fails with the worktree made), it stays in the record of the
    /// ownership that asked, to remove ([`Jobs::cleared`]). `making` is
    /// held until it is the lane's or left to remove.
    fn worktree_made(
        &mut self,
        id: LaneId,
        asked: Asked,
        making: Making,
        made: Result<WorktreeRefs, GitError>,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, MadeError> {
        let awaited = self.awaits(id, &asked, cx);
        let turn_ended = awaited
            && (self.lanes)
                .update(cx, |store, _| store.worktree_jobs.making.remove(&id))
                .is_some_and(|(_, turn_ended)| turn_ended);
        let made = match made {
            Ok(refs) if awaited && self.lanes.read(cx).lane(id).is_some() => {
                let path = refs.path.clone();
                self.lanes.update(cx, |store, cx| {
                    let jobs = &mut store.worktree_jobs;
                    jobs.cleared.retain(|held| held.namespace != refs.namespace);
                    store.set_worktree(LaneWorktree::restored(id, refs, Ledger::default()));
                    cx.notify();
                });
                if turn_ended {
                    self.end_worktree_turn(id, cx).detach();
                }
                return Ok(path);
            }
            // No longer awaited, or the lane was cleared meanwhile.
            Ok(_) => Err(MadeError::Superseded),
            Err(error) => {
                if awaited {
                    self.lane_not_made(id, cx);
                }
                Err(MadeError::Git(error))
            }
        };
        drop(making);
        self.clear_lane_worktrees(cx);
        made
    }

    /// Worktree lane `id`, its worktree not made: it ends and is cleared,
    /// its number spent.
    fn lane_not_made(&mut self, id: LaneId, cx: &mut Context<Self>) {
        self.lanes.update(cx, |store, cx| {
            store.end_and_clear(id);
            cx.notify();
        });
    }

    /// Worktree lane `id`'s turn ends, signalled by its host (an ACP
    /// prompt response, a terminal exiting, Review lane): its worktree is
    /// frozen as the next revision in the background, and that revision,
    /// against the one before, becomes the lane's turn
    /// ([`LaneStore::set_changeset`]), the lane's state moving as a frozen
    /// worktree lane's does ([`fe_editor::lane::Lane::freeze`]). A worktree
    /// with nothing new since its newest revision (or, before any, its
    /// base) ends the turn as it is. One lane's freezes run one at a time:
    /// a turn end while one runs freezes again once it is in, and one
    /// while the worktree is being made, once it is made.
    pub(crate) fn end_worktree_turn(&mut self, id: LaneId, cx: &mut Context<Self>) -> Task<()> {
        let asked = self.lanes.update(cx, |store, _| {
            if let Some((_, asked)) = store.worktree_jobs.making.get_mut(&id) {
                *asked = true;
                return None;
            }
            let refs = store.worktree(id)?.refs.clone();
            match store.worktree_jobs.freezing.entry(refs.namespace.clone()) {
                Entry::Occupied(mut running) => {
                    running.get_mut().1 = true;
                    None
                }
                Entry::Vacant(free) => {
                    let ticket = ticket();
                    free.insert((ticket, false));
                    Some((refs, ticket))
                }
            }
        });
        let Some((refs, ticket)) = asked else {
            return Task::ready(());
        };
        let namespace = refs.namespace.clone();
        let newest = refs.revisions.last().map(|revision| revision.k);
        let Some((root, grant)) = self.lane_git(cx) else {
            self.freeze_done(&namespace, ticket, cx);
            return Task::ready(());
        };
        let frozen = cx.background_spawn(async move { freeze_and_read(refs, &root, &grant) });
        cx.spawn(async move |this, cx| {
            let frozen = frozen.await;
            let window = this
                .read_with(cx, |workbench, cx| workbench.lanes.read(cx).window())
                .ok()
                .flatten();
            let landed = window.and_then(|window| {
                window
                    .update(cx, |_, window, cx| {
                        this.update(cx, |workbench, cx| {
                            let again = workbench.freeze_done(&namespace, ticket, cx)?;
                            if workbench.worktree_is(id, &namespace, newest, cx) {
                                workbench.frozen(id, frozen, window, cx);
                            }
                            Some(again)
                        })
                    })
                    .ok()
            });
            let again = match landed {
                Some(Ok(again)) => again,
                _ => this
                    .update(cx, |workbench, cx| {
                        workbench.freeze_done(&namespace, ticket, cx)
                    })
                    .ok()
                    .flatten(),
            };
            if again == Some(true) {
                let next = this.update(cx, |workbench, cx| workbench.end_worktree_turn(id, cx));
                if let Ok(next) = next {
                    next.await;
                }
            }
        })
    }

    /// The freeze `ticket` of the worktree whose refs are `namespace` is
    /// in: whether another turn end came meanwhile; `None` if the request
    /// is no longer the one awaited (another root's store now). A cleared
    /// lane's worktree waiting on it can be removed now.
    fn freeze_done(
        &mut self,
        namespace: &str,
        ticket: u64,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let again = self.lanes.update(cx, |store, _| {
            let freezing = &mut store.worktree_jobs.freezing;
            let current = freezing
                .get(namespace)
                .is_some_and(|(held, _)| *held == ticket);
            current
                .then(|| freezing.remove(namespace))
                .flatten()
                .map(|(_, again)| again)
        });
        self.clear_lane_worktrees(cx);
        again
    }

    /// Whether lane `id`'s worktree is still the one whose refs are
    /// `namespace`, its newest revision `newest`.
    fn worktree_is(
        &self,
        id: LaneId,
        namespace: &str,
        newest: Option<u32>,
        cx: &gpui::App,
    ) -> bool {
        (self.lanes.read(cx).worktree(id)).is_some_and(|worktree| {
            worktree.refs.namespace == namespace
                && worktree.refs.revisions.last().map(|revision| revision.k) == newest
        })
    }

    /// What [`Workbench::end_worktree_turn`] froze: projected and set as
    /// the lane's turn.
    fn frozen(
        &mut self,
        id: LaneId,
        frozen: Result<Frozen, GitError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (revision, files) = match frozen {
            Ok(Frozen::Revision(revision, files)) => (revision, files),
            Ok(Frozen::Unchanged(tree)) => return self.lane_frozen(id, tree, cx),
            Err(error) => {
                log::warn!("lane {}: {error}", id.get());
                return;
            }
        };
        let tree = TreeId(revision.tree.as_str().into());
        let k = revision.k;
        let Some(changeset) = self.project_revision(id, revision, &files, cx) else {
            return;
        };
        if !changeset.is_resolved() {
            LaneStore::set_changeset(self, id, changeset, None, window, cx);
        }
        log::debug!("lane {} froze r{k}", id.get());
        self.lane_frozen(id, tree, cx);
    }

    /// Lane `id`'s revision `revision`, with `files` its changes since the
    /// one before, taken as its newest and projected onto the user's
    /// buffers.
    fn project_revision(
        &mut self,
        id: LaneId,
        revision: FrozenRevision,
        files: &[RevisionFile],
        cx: &mut Context<Self>,
    ) -> Option<Changeset> {
        let origin = self.lane_origin(id, cx)?;
        let editors = self.file_editors(cx);
        let mut made = Made::lending(self.lane_buffers(cx));
        let mut worktree = self.lanes.read(cx).worktree(id)?.clone();
        let k = revision.k;
        worktree.push(revision);
        let changeset = with_editors(&editors, &mut made, cx, |set| {
            worktree.project(k, files, set, origin)
        });
        self.lanes.update(cx, |store, cx| {
            store.set_worktree(worktree);
            cx.notify();
        });
        Some(changeset)
    }

    /// Lane `id`'s edits' origin: its agent, and its first session.
    fn lane_origin(&self, id: LaneId, cx: &gpui::App) -> Option<Origin> {
        let lane = self.lanes.read(cx).lane(id)?;
        Some(Origin::Ai {
            agent: lane.agent.clone(),
            session: lane
                .sessions
                .first()
                .cloned()
                .unwrap_or_else(|| Arc::from("")),
        })
    }

    /// Lane `id` frozen at `tree`: its newest revision, its turn ended (or
    /// back to review once decided), counted as its work stands now.
    fn lane_frozen(&mut self, id: LaneId, tree: TreeId, cx: &mut Context<Self>) {
        self.sync_lanes(cx);
        self.lanes.update(cx, |store, cx| {
            store.freeze(id, tree);
            cx.notify();
        });
    }

    /// After a restart, each worktree lane's revisions with hunks undecided
    /// are projected again as the ledger says, then its worktree is frozen
    /// once: its terminal isn't restored.
    pub(crate) fn restore_lane_worktrees(&mut self, cx: &mut Context<Self>) {
        self.clear_lane_worktrees(cx);
        let Some((root, grant)) = self.lane_git(cx) else {
            return;
        };
        let worktrees: Vec<(LaneId, WorktreeRefs, Vec<u32>)> = (self.lanes.read(cx).worktrees())
            .map(|worktree| (worktree.lane, worktree.refs.clone(), worktree.undecided()))
            .collect();
        let generation = self.lanes.read(cx).worktree_jobs.generation;
        for (id, refs, undecided) in worktrees {
            let (root, grant) = (root.clone(), grant.clone());
            let namespace = refs.namespace.clone();
            let read = cx.background_spawn(async move {
                let repo = repo_at(&root, &grant)?;
                (undecided.into_iter())
                    .map(|k| Ok((k, LaneWorktree::revision_files(&refs, &repo, k)?)))
                    .collect::<Result<Vec<_>, GitError>>()
            });
            cx.spawn(async move |this, cx| {
                let read = read.await;
                let frozen = this.update(cx, |workbench, cx| {
                    // A lane cleared, or a root left (or left and come back
                    // to), meanwhile: nothing.
                    let store = workbench.lanes.read(cx);
                    let here = store.worktree_jobs.generation == generation
                        && (store.worktree(id))
                            .is_some_and(|worktree| worktree.refs.namespace == namespace);
                    here.then(|| {
                        workbench.rebuild(id, read, cx);
                        workbench.end_worktree_turn(id, cx)
                    })
                });
                if let Ok(Some(frozen)) = frozen {
                    frozen.await;
                }
            })
            .detach();
        }
    }

    /// Lane `id`'s undecided revisions, read, projected again as turns of
    /// its work.
    fn rebuild(
        &mut self,
        id: LaneId,
        read: Result<Vec<(u32, Vec<RevisionFile>)>, GitError>,
        cx: &mut Context<Self>,
    ) {
        let read = match read {
            Ok(read) => read,
            Err(error) => return log::warn!("lane {}: {error}", id.get()),
        };
        let Some(origin) = self.lane_origin(id, cx) else {
            return;
        };
        let Some(mut worktree) = self.lanes.read(cx).worktree(id).cloned() else {
            return;
        };
        // A revision already a turn here (the record taken again as trust
        // came back) stays as it is.
        let held = self.lanes.read(cx).turn_ids(id);
        let editors = self.file_editors(cx);
        let mut made = Made::lending(self.lane_buffers(cx));
        let turns: Vec<Changeset> = with_editors(&editors, &mut made, cx, |set| {
            (read.iter())
                .filter(|(k, _)| !held.contains(&turn_id(id, *k)))
                .map(|(k, files)| worktree.project(*k, files, set, origin.clone()))
                .collect()
        });
        self.lanes.update(cx, |store, _| {
            store.set_worktree(worktree);
            for changeset in turns.into_iter().filter(|turn| !turn.is_resolved()) {
                store.keep_changeset(id, changeset);
            }
        });
        self.sync_lanes(cx);
    }

    /// Removes the cleared lanes' worktrees and refs in the background,
    /// each once at a time, as their root's lanes' owner with the root's
    /// own grant: not one still being frozen. Each removed leaves the
    /// record; one that couldn't be stays in it, tried again the next time
    /// the record is saved or taken.
    pub(crate) fn clear_lane_worktrees(&mut self, cx: &mut Context<Self>) {
        if self.lanes.read(cx).record_dir().is_none() {
            return;
        }
        let Some((root, grant)) = self.lane_git(cx) else {
            return;
        };
        let start: Vec<WorktreeRefs> = self.lanes.update(cx, |store, _| {
            let jobs = &mut store.worktree_jobs;
            let start: Vec<WorktreeRefs> = (jobs.cleared.iter())
                .filter(|refs| {
                    !jobs.removing.contains(&refs.namespace)
                        && !jobs.freezing.contains_key(&refs.namespace)
                        && !Making::is(&refs.path)
                })
                .cloned()
                .collect();
            jobs.removing
                .extend(start.iter().map(|refs| refs.namespace.clone()));
            start
        });
        let generation = self.lanes.read(cx).worktree_jobs.generation;
        for refs in start {
            let (root, grant) = (root.clone(), grant.clone());
            let namespace = refs.namespace.clone();
            let cleared = cx.background_spawn(async move {
                repo_at(&root, &grant).and_then(|repo| LaneWorktree::clear(&refs, &repo))
            });
            cx.spawn(async move |this, cx| {
                let cleared = cleared.await;
                this.update(cx, |workbench, cx| {
                    workbench.lanes.update(cx, |store, cx| {
                        let jobs = &mut store.worktree_jobs;
                        if jobs.generation != generation || !jobs.removing.remove(&namespace) {
                            return;
                        }
                        match cleared {
                            Ok(()) => {
                                jobs.cleared.retain(|refs| refs.namespace != namespace);
                                cx.notify();
                            }
                            Err(error) => log::warn!("lanes: {namespace}: {error}"),
                        }
                    })
                })
                .ok();
            })
            .detach();
        }
    }

    /// The worktree watcher's debounced check: if lane `id`'s live tree no
    /// longer equals its newest revision's, the agent wrote again, and its
    /// next turn starts ([`fe_editor::lane::Lane::observe_tree`]). Not
    /// while it is being frozen, and only if it is still the worktree and
    /// revision it read.
    #[allow(dead_code)] // The worktree watcher (card 19) calls it.
    pub(crate) fn check_lane_tree(&mut self, id: LaneId, cx: &mut Context<Self>) -> Task<()> {
        let refs = (self.lanes.read(cx).worktree(id)).map(|worktree| worktree.refs.clone());
        let (Some(refs), Some((_, grant))) = (refs, self.lane_git(cx)) else {
            return Task::ready(());
        };
        let namespace = refs.namespace.clone();
        let newest = refs.revisions.last().map(|revision| revision.k);
        let freezing = |workbench: &Workbench, namespace: &str, cx: &gpui::App| {
            (workbench.lanes.read(cx).worktree_jobs.freezing).contains_key(namespace)
        };
        if freezing(self, &namespace, cx) {
            return Task::ready(());
        }
        let generation = self.lanes.read(cx).worktree_jobs.generation;
        let live = cx.background_spawn(async move { LaneWorktree::live_tree(&refs, &grant) });
        cx.spawn(async move |this, cx| {
            let Ok(live) = live.await else {
                return;
            };
            this.update(cx, |workbench, cx| {
                if freezing(workbench, &namespace, cx)
                    || workbench.lanes.read(cx).worktree_jobs.generation != generation
                    || !workbench.worktree_is(id, &namespace, newest, cx)
                {
                    return;
                }
                workbench.lanes.update(cx, |store, cx| {
                    if store.observe_tree(id, &TreeId(live.into())) == Some(LaneState::Working) {
                        cx.notify();
                    }
                });
            })
            .ok();
        })
    }
}

#[cfg(test)]
#[path = "lane_worktree_tests.rs"]
mod lane_worktree_tests;
