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
//! - **`agent.review_lane`** ends the lane's turn (freezing it) and shows
//!   its work. A terminal lane's turn also ends when its terminal closes,
//!   and starts again when the watcher on its worktree sees it written
//!   ([`Workbench::watch_lane_worktree`]).
//! - **`agent.update_lane`** brings the user's saved tree into the worktree
//!   ([`LaneWorktree::import`]): refused while the newest revision has hunks
//!   undecided, the worktree has anything since it, or the two trees
//!   conflict. What it changes is committed from the frozen trees as an
//!   imported revision, never reviewed: the next revision's diff is against
//!   it. What it moves out of the worktree is kept beside it until the lane
//!   is cleared.
//! - **In the background** ([`Jobs`]): a lane's freezes run one at a time,
//!   and each completion (a worktree made, a revision frozen, a tree
//!   checked) lands only if its lane and root still await it. A cleared
//!   lane's worktree and refs stay in the record until they are removed,
//!   and so does a worktree being made, written there before git starts,
//!   until it is its lane's or removed.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use fe_buffer::{BufferId, HunkStatus, Origin, ProposedChange};
use fe_editor::{
    BufferSet, Changeset,
    changeset::FileNow,
    lane::{Backing, LaneEvent, LaneId, LaneKind, LaneState, TreeId},
    lane_project,
};
use fe_git::{ChangeKind, EntryMode, GitError, Grant, RefNamespace, Repo, TreeEntry};
use fe_project::{ProjectWatcher, beneath, fs_ops};
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Context, Task, Window};
use kiln_l10n::{tr, verbatim};
use serde::{Deserialize, Serialize};

use crate::{
    Workbench,
    ai_changes_buffers::{Made, with_editors},
    lane_record::{RecordError, RecordWorker, Refused},
    lanes::LaneStore,
    workbench::toast::{self, Toast},
};

/// How long the worktree watcher gathers events before the tree is checked.
pub(crate) const WATCH_DEBOUNCE: Duration = Duration::from_millis(300);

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
    /// The user's tree Update lane last brought in, a commit: what the next
    /// one merges from. Before any, `base`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user: Option<String>,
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
    /// Made by Update lane: never reviewed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) imported: bool,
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
            user: None,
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
        // What Update lane moved out of it goes with it.
        if removed.is_ok()
            && let Err(error) = std::fs::remove_dir_all(displaced_dir(&refs.path))
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!("{}: {error}", refs.path.display());
        }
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
            imported: false,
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

/// Why Update lane didn't bring the user's tree in.
#[derive(Debug)]
pub(crate) enum UpdateRefused {
    /// The lane has no worktree.
    NoWorktree,
    /// The worktree is being made, frozen or updated, or its folder can't be
    /// written for it now.
    Busy,
    /// Revision `k`, the newest, has hunks undecided.
    Undecided(u32),
    /// The worktree has changes since its newest revision.
    Changed,
    /// Files both changed that can't be merged: nothing was written.
    Conflicts(Vec<PathBuf>),
    /// Writing stopped partway, for the reason held: what was written is
    /// the imported revision.
    Partly(Box<UpdateRefused>),
    Git(GitError),
    Io(std::io::Error),
}

impl From<GitError> for UpdateRefused {
    fn from(error: GitError) -> Self {
        UpdateRefused::Git(error)
    }
}

impl From<std::io::Error> for UpdateRefused {
    fn from(error: std::io::Error) -> Self {
        UpdateRefused::Io(error)
    }
}

impl UpdateRefused {
    /// The toast's text.
    pub(crate) fn message(&self) -> String {
        match self {
            UpdateRefused::NoWorktree => tr!("workbench-lane-update-no-worktree"),
            UpdateRefused::Busy => tr!("workbench-lane-update-busy"),
            UpdateRefused::Undecided(k) => tr!("workbench-lane-update-undecided", revision = *k),
            UpdateRefused::Changed => tr!("workbench-lane-update-changed"),
            UpdateRefused::Conflicts(paths) => {
                let names: Vec<String> = (paths.iter())
                    .map(|path| path.display().to_string())
                    .collect();
                tr!(
                    "workbench-lane-update-conflicts",
                    count = names.len(),
                    files = names.join(verbatim!(", "))
                )
            }
            UpdateRefused::Partly(why) => {
                tr!("workbench-lane-update-partly", reason = why.message())
            }
            UpdateRefused::Git(error) => {
                tr!("workbench-lane-update-failed", error = error.to_string())
            }
            UpdateRefused::Io(error) => {
                tr!("workbench-lane-update-failed", error = error.to_string())
            }
        }
        .to_string()
    }
}

/// `base`→`theirs` made to `ours` too, each of the three a file's text:
/// `None` where both changed the same or neighbouring rows differently.
/// Line endings are `ours`'.
fn merge_texts(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let crlf = ours.contains("\r\n");
    let (base, ours, theirs) = (
        lane_project::lf(base),
        lane_project::lf(ours),
        lane_project::lf(theirs),
    );
    let mine = ledger_hunks(&base, &ours);
    let mut brought = Vec::new();
    for mut hunk in ledger_hunks(&base, &theirs) {
        let same = |held: &LedgerHunk| {
            (held.start, held.end, &held.new_text) == (hunk.start, hunk.end, &hunk.new_text)
        };
        if mine.iter().any(same) {
            continue;
        }
        if (mine.iter()).any(|held| held.start <= hunk.end && hunk.start <= held.end) {
            return None;
        }
        let shift: isize = (mine.iter())
            .filter(|held| held.end < hunk.start)
            .map(|held| held.new_text.len() as isize - held.old_text.len() as isize)
            .sum();
        hunk.start = hunk.start.checked_add_signed(shift)?;
        hunk.end = hunk.end.checked_add_signed(shift)?;
        brought.push(hunk);
    }
    let merged = apply(&ours, brought.iter())?;
    Some(match crlf {
        true => merged.replace('\n', "\r\n"),
        false => merged,
    })
}

/// One path Update lane changes in the worktree: what must be there, and
/// what the imported revision holds, `None` for nothing.
#[derive(Debug)]
struct Change {
    before: Option<TreeEntry>,
    after: Option<TreeEntry>,
    /// What `after` is on disk: a file's bytes as checked out, a link's
    /// target.
    bytes: Vec<u8>,
}

/// What Update lane makes of one path.
#[derive(Debug)]
enum Merged {
    /// The worktree's stays.
    Keep,
    Take(Option<TreeEntry>),
    Conflict,
}

/// The path whose entry was `base` when the user's tree was last brought
/// in, now `ours` in the worktree's newest revision and `theirs` in the
/// user's saved tree: the three merged by kind, mode and text.
fn merge_entry(
    repo: &Repo,
    base: Option<TreeEntry>,
    ours: Option<TreeEntry>,
    theirs: Option<TreeEntry>,
) -> Result<Merged, GitError> {
    // A folder's files are paths of their own.
    let entry = |held: Option<TreeEntry>| held.filter(|held| held.mode != EntryMode::Folder);
    let (base, ours, theirs) = (entry(base), entry(ours), entry(theirs));
    if theirs == base || theirs == ours {
        return Ok(Merged::Keep);
    }
    let submodule = |held: &Option<TreeEntry>| {
        (held.as_ref()).is_some_and(|held| held.mode == EntryMode::Submodule)
    };
    // A submodule is another repository's checkout: not brought in.
    if submodule(&theirs) || (theirs.is_none() && submodule(&base)) {
        return Ok(Merged::Keep);
    }
    if submodule(&ours) || submodule(&base) {
        return Ok(Merged::Conflict);
    }
    if ours == base {
        return Ok(Merged::Take(theirs));
    }
    let file = |held: &TreeEntry| matches!(held.mode, EntryMode::File | EntryMode::Executable);
    let (Some(base), Some(ours), Some(theirs)) = (base, ours, theirs) else {
        return Ok(Merged::Conflict);
    };
    if ![&base, &ours, &theirs].into_iter().all(file) {
        return Ok(Merged::Conflict);
    }
    // Two modes: whichever side changed it.
    let mode = match ours.mode == base.mode {
        true => theirs.mode,
        false => ours.mode,
    };
    let id = if ours.id == base.id {
        theirs.id.clone()
    } else if theirs.id == base.id || theirs.id == ours.id {
        ours.id.clone()
    } else {
        let text = |id: &str| -> Result<Option<String>, GitError> {
            let bytes = repo.blob(id)?;
            Ok((!bytes.contains(&0))
                .then(|| String::from_utf8(bytes).ok())
                .flatten())
        };
        let texts = (text(&base.id)?, text(&ours.id)?, text(&theirs.id)?);
        let (Some(base), Some(ours), Some(theirs)) = texts else {
            return Ok(Merged::Conflict);
        };
        let Some(merged) = merge_texts(&base, &ours, &theirs) else {
            return Ok(Merged::Conflict);
        };
        repo.write_blob(merged.as_bytes())?
    };
    let merged = TreeEntry { mode, id };
    Ok(match merged == ours {
        true => Merged::Keep,
        false => Merged::Take(Some(merged)),
    })
}

/// What is at a path of the worktree, looked up following no link.
#[derive(Debug)]
enum Found {
    Nothing,
    /// A file or a link where a folder on the way should be.
    Blocked,
    Folder,
    /// A link, and what it names. Windows reads none here.
    #[cfg_attr(not(unix), allow(dead_code))]
    Link(Vec<u8>),
    File {
        bytes: Vec<u8>,
        executable: bool,
    },
    Other,
}

/// The worktree Update lane writes, held open: every path is reached from
/// it a folder at a time, following no link (fe-project's `beneath`), so
/// nothing the running agent swaps in leads a write or a removal out of it.
#[derive(Debug)]
struct Beneath {
    dir: File,
    /// The worktree, its parent's links resolved.
    root: PathBuf,
}

impl Beneath {
    /// The worktree at `path`, which must be a folder itself.
    fn open(path: &Path) -> io::Result<Self> {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let parent = dunce::canonicalize(parent)?;
        let dir = beneath::open_folder_in(&beneath::open_folder(&parent)?, name)?;
        Ok(Beneath {
            dir,
            root: parent.join(name),
        })
    }

    /// The folder `rel`, made on the way if `make`.
    fn folder(&self, rel: &Path, make: bool) -> io::Result<File> {
        let mut at = self.dir.try_clone()?;
        for name in rel.iter() {
            at = match beneath::open_folder_in(&at, name) {
                Err(error) if make && error.kind() == io::ErrorKind::NotFound => {
                    match beneath::create_folder_in(&at, name) {
                        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                            return Err(error);
                        }
                        _ => beneath::open_folder_in(&at, name)?,
                    }
                }
                opened => opened?,
            };
        }
        Ok(at)
    }

    /// `rel`'s folder, made on the way if `make`, and its name.
    fn parent<'a>(&self, rel: &'a Path, make: bool) -> io::Result<(File, &'a OsStr)> {
        let name = rel.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let folder = self.folder(rel.parent().unwrap_or(Path::new("")), make)?;
        Ok((folder, name))
    }

    fn look(&self, rel: &Path) -> io::Result<Found> {
        match self.parent(rel, false) {
            Ok((folder, name)) => look_in(&folder, name),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Found::Nothing),
            Err(error) if beneath::is_link_or_not_folder(&error) => Ok(Found::Blocked),
            Err(error) => Err(error),
        }
    }

    /// Whether `rel` is as `change` found it, in `repo`, the worktree's.
    fn unchanged(
        &self,
        repo: &Repo,
        rel: &Path,
        change: &Change,
        found: &Found,
    ) -> Result<bool, UpdateRefused> {
        Ok(match (&change.before, found) {
            (None, Found::Nothing) => true,
            (Some(before), Found::Link(target)) => {
                before.mode == EntryMode::Symlink && repo.blob(&before.id)? == *target
            }
            (Some(before), Found::File { bytes, executable }) => {
                let mode = match executable {
                    true => EntryMode::Executable,
                    false => EntryMode::File,
                };
                (!cfg!(unix) || before.mode == mode)
                    && before.mode != EntryMode::Symlink
                    && (repo.added_blob_id(bytes, &repo.workdir().join(rel))? == before.id
                        || repo.blob(&before.id)? == *bytes)
            }
            _ => false,
        })
    }

    /// Whether everything in folder `rel` is among the paths `plan`
    /// removes.
    fn emptied(&self, root: &Path, rel: &Path, plan: &BTreeMap<PathBuf, Change>) -> bool {
        // Only to look: nothing is written by this path.
        let Ok(entries) = std::fs::read_dir(root.join(rel)) else {
            return false;
        };
        entries.into_iter().all(|entry| {
            let Ok(entry) = entry else {
                return false;
            };
            let rel = rel.join(entry.file_name());
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => self.emptied(root, &rel, plan),
                Ok(_) => plan.get(&rel).is_some_and(|change| change.after.is_none()),
                Err(_) => false,
            }
        })
    }

    /// Makes `change` at `rel`, if it is still as it was found. Nothing the
    /// agent saves meanwhile is lost: the entry there is moved out to
    /// [`displaced_dir`] and checked again, and is kept there until the lane
    /// is cleared, for a handle still open on it to write; a new one is
    /// written beside its place and moved in only where nothing is. One
    /// moved out that isn't as expected goes back, unless something has
    /// taken its place.
    fn make(&self, repo: &Repo, rel: &Path, change: &Change) -> Result<(), UpdateRefused> {
        let found = self.look(rel)?;
        if !self.unchanged(repo, rel, change, &found)? {
            return Err(UpdateRefused::Changed);
        }
        import_step(ImportStep::Checked(rel));
        let (folder, name) = self.parent(rel, change.after.is_some())?;
        let path = self.root.join(rel);
        let new = match &change.after {
            None => None,
            Some(after) => {
                let temp = unique(verbatim!(".tenmoku-update-"));
                if let Err(error) = write_entry(&folder, &temp, name, after.mode, &change.bytes) {
                    beneath::remove_file_in(&folder, &temp).ok();
                    return Err(error.into());
                }
                Some(temp)
            }
        };
        let discard = || {
            if let Some(temp) = &new {
                beneath::remove_file_in(&folder, temp).ok();
            }
        };
        let displaced = match &change.before {
            None => None,
            Some(_) => match self.displace(repo, rel, change) {
                Ok(kept) => Some(kept),
                Err(error) => {
                    discard();
                    return Err(error);
                }
            },
        };
        import_step(ImportStep::Displaced(rel));
        if let Some(temp) = &new {
            let name = name.to_str().ok_or(io::ErrorKind::InvalidInput);
            let moved = name.map_err(io::Error::from).and_then(|name| {
                fs_ops::rename(&self.root, &path.with_file_name(temp), name).map(drop)
            });
            if let Err(error) = moved {
                discard();
                // Taken: the agent's newer entry stands.
                if error.kind() == io::ErrorKind::AlreadyExists {
                    return Err(UpdateRefused::Changed);
                }
                if let Some(kept) = &displaced {
                    self.put_back(kept, &path);
                }
                return Err(error.into());
            }
        }
        if change.after.is_none() {
            // Folders it leaves empty go with it.
            for dir in rel.ancestors().skip(1) {
                let removed = (self.parent(dir, false))
                    .and_then(|(folder, name)| beneath::remove_folder_in(&folder, name));
                if removed.is_err() {
                    break;
                }
            }
        }
        Ok(())
    }

    /// The worktree's folder's parent, which holds it and
    /// [`displaced_dir`].
    fn lanes(&self) -> &Path {
        self.root.parent().unwrap_or(&self.root)
    }

    /// Moves the entry at `rel` out of the worktree, and checks it is the
    /// one `change` expects there, putting it back if not. Where it is kept.
    fn displace(&self, repo: &Repo, rel: &Path, change: &Change) -> Result<PathBuf, UpdateRefused> {
        let path = self.root.join(rel);
        let aside = displaced_dir(&self.root);
        std::fs::create_dir_all(&aside)?;
        let name = unique(verbatim!(""));
        let kept = fs_ops::move_into(self.lanes(), &path, &aside, &name).map_err(|error| {
            match error.kind() {
                io::ErrorKind::NotFound => UpdateRefused::Changed,
                _ => error.into(),
            }
        })?;
        let found = beneath::open_folder(&aside)
            .and_then(|folder| look_in(&folder, &name))
            .map_err(UpdateRefused::from)
            .and_then(|found| self.unchanged(repo, rel, change, &found));
        if matches!(found, Ok(true)) {
            return Ok(kept);
        }
        self.put_back(&kept, &path);
        Err(found.err().unwrap_or(UpdateRefused::Changed))
    }

    /// Moves the entry kept at `kept` back to `path`, unless something is
    /// there now: it replaces nothing.
    fn put_back(&self, kept: &Path, path: &Path) {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        if let Err(error) = fs_ops::move_into(self.lanes(), kept, folder, name) {
            log::warn!("{}: kept at {}: {error}", path.display(), kept.display());
        }
    }
}

/// Where the entries Update lane moves out of the worktree at `path` are
/// kept, beside it.
fn displaced_dir(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(verbatim!(".displaced"));
    path.with_file_name(name)
}

/// A name nothing else has, starting `prefix`.
fn unique(prefix: &str) -> OsString {
    static NAMES: AtomicU64 = AtomicU64::new(0);
    let since = (SystemTime::UNIX_EPOCH.elapsed()).map_or(0, |since| since.as_nanos());
    let mut name = OsString::from(prefix);
    name.push(format!(
        "{}-{since}-{}",
        std::process::id(),
        NAMES.fetch_add(1, Ordering::Relaxed)
    ));
    name
}

/// What is at `name` in `folder`, following no link.
fn look_in(folder: &File, name: &OsStr) -> io::Result<Found> {
    if beneath::open_folder_in(folder, name).is_ok() {
        return Ok(Found::Folder);
    }
    let mut file = match beneath::open_file_in(folder, name) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Found::Nothing),
        #[cfg(unix)]
        Err(error) if beneath::is_link_or_not_folder(&error) => {
            let target = beneath::read_link_in(folder, name)?;
            return Ok(Found::Link(target.into_encoded_bytes()));
        }
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Ok(Found::Other);
    }
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt as _;
        metadata.permissions().mode() & 0o100 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Found::File { bytes, executable })
}

/// Makes entry `temp` in `folder`, to be renamed to `name`: a link naming
/// `bytes`, or a file holding them, with the permissions of the file at
/// `name`, if one is there, and `mode`'s.
fn write_entry(
    folder: &File,
    temp: &OsStr,
    name: &OsStr,
    mode: EntryMode,
    bytes: &[u8],
) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::{ffi::OsStrExt as _, fs::PermissionsExt as _};
        if mode == EntryMode::Symlink {
            return beneath::symlink_in(folder, temp, OsStr::from_bytes(bytes));
        }
        let executable = mode == EntryMode::Executable;
        let new = if executable { 0o777 } else { 0o666 };
        let held = (beneath::open_file_in(folder, name))
            .and_then(|file| file.metadata())
            .ok()
            .filter(std::fs::Metadata::is_file);
        let mut file = beneath::create_new_with_mode_in(folder, temp, new)?;
        file.write_all(bytes)?;
        if let Some(held) = held {
            let held = held.permissions().mode() & 0o7777;
            let mode = match executable {
                true => held | ((held & 0o444) >> 2),
                false => held & !0o111,
            };
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (name, mode);
        beneath::create_new_in(folder, temp)?.write_all(bytes)
    }
}

/// Where a test steps into [`LaneWorktree::import`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportStep<'a> {
    /// The user's tree is frozen: nothing is planned yet.
    Snapshot,
    /// The worktree's path, relative, is about to be changed.
    Write(&'a Path),
    /// It was found as planned: nothing is moved yet.
    Checked(&'a Path),
    /// What was there is moved out, checked again: nothing new is there
    /// yet.
    Displaced(&'a Path),
}

#[cfg(test)]
type ImportHook = Box<dyn FnMut(ImportStep<'_>)>;

#[cfg(test)]
thread_local! {
    /// What a test runs at each [`ImportStep`] of an import on its thread.
    static IMPORT_HOOK: RefCell<Option<ImportHook>> = const { RefCell::new(None) };
}

fn import_step(step: ImportStep<'_>) {
    #[cfg(test)]
    IMPORT_HOOK.with_borrow_mut(|hook| {
        if let Some(hook) = hook {
            hook(step);
        }
    });
    #[cfg(not(test))]
    let _ = step;
}

/// What [`LaneWorktree::import`] did.
#[derive(Debug)]
pub(crate) struct Imported {
    /// The user's tree, if all it changed was brought in.
    pub(crate) user: Option<String>,
    /// The imported revision, none if the worktree had it all already.
    pub(crate) revision: Option<FrozenRevision>,
    /// Why only some of it was: what `revision` holds.
    pub(crate) stopped: Option<Box<UpdateRefused>>,
}

impl LaneWorktree {
    /// Brings the saved tree of the repository holding `root` (tracked and
    /// untracked files as on disk) into the worktree in `refs`. What the
    /// user changed since the last time (or since the base) is merged with
    /// what the worktree changed since: an entry only the user changed is
    /// taken as it is, a text both changed is merged by rows. The imported
    /// revision is committed from the two frozen trees, never read back
    /// from the live worktree, so whatever the agent writes meanwhile is in
    /// the next review. Refused, with nothing written, if the worktree has
    /// changes since its newest revision or a path can't be merged. Should a
    /// write fail partway, the imported revision holds what was written.
    /// Blocks until git exits.
    pub(crate) fn import(
        refs: &WorktreeRefs,
        root: &Path,
        grant: &Grant,
    ) -> Result<Imported, UpdateRefused> {
        let worktree = repo_at(&refs.path, grant)?;
        let user = repo_at(root, grant)?;
        let newest = refs.revisions.last();
        let (ours, tree) = match newest {
            Some(revision) => (revision.commit.clone(), revision.tree.clone()),
            None => (refs.base.clone(), worktree.tree_id(&refs.base)?),
        };
        if worktree.worktree_tree()? != tree {
            return Err(UpdateRefused::Changed);
        }
        let k = newest.map_or(1, |revision| revision.k + 1);
        let namespace = |prefix: &str| {
            RefNamespace::new(prefix).ok_or_else(|| GitError::Gix(refs.namespace.clone()))
        };
        let users = namespace(&format!(verbatim!("{}/user"), refs.namespace))?;
        let theirs = user.freeze(&users, k, None, verbatim!("user"))?.commit;
        import_step(ImportStep::Snapshot);
        let from = refs.user.as_deref().unwrap_or(&refs.base);
        let mut plan = BTreeMap::new();
        let mut conflicts = Vec::new();
        for file in user.changed_files(from, &theirs)? {
            let Ok(rel) = file.path.strip_prefix(user.workdir()) else {
                continue;
            };
            let at = |commit: &str| user.entry_at(commit, &file.path);
            let before = at(&ours)?;
            match merge_entry(&worktree, at(from)?, before.clone(), at(&theirs)?)? {
                Merged::Keep => {}
                Merged::Conflict => conflicts.push(rel.to_owned()),
                Merged::Take(after) => {
                    let before = before.filter(|held| held.mode != EntryMode::Folder);
                    let bytes = match &after {
                        None => Vec::new(),
                        Some(held) if held.mode == EntryMode::Symlink => worktree.blob(&held.id)?,
                        Some(held) => {
                            worktree.checkout_bytes(&held.id, &worktree.workdir().join(rel))?
                        }
                    };
                    let change = Change {
                        before,
                        after,
                        bytes,
                    };
                    plan.insert(rel.to_owned(), change);
                }
            }
        }
        let held = Beneath::open(&refs.path)?;
        for (rel, change) in &plan {
            let link = (change.after.as_ref()).is_some_and(|held| held.mode == EntryMode::Symlink);
            let there = held.look(rel)?;
            let writable = match &there {
                // A file in the way that the plan removes.
                Found::Blocked | Found::Nothing if change.before.is_none() => {
                    (rel.ancestors().skip(1))
                        .filter(|dir| !dir.as_os_str().is_empty())
                        .all(|dir| match held.look(dir) {
                            Ok(Found::Nothing | Found::Folder | Found::Blocked) => true,
                            _ => (plan.get(dir)).is_some_and(|change| change.after.is_none()),
                        })
                }
                // A folder in the way that the plan empties.
                Found::Folder if change.before.is_none() => held.emptied(&refs.path, rel, &plan),
                found => held.unchanged(&worktree, rel, change, found)?,
            };
            // Windows makes no links here, and a name moved in must be text.
            let unnamed =
                change.after.is_some() && rel.file_name().and_then(OsStr::to_str).is_none();
            if !writable || unnamed || (link && !cfg!(unix)) {
                conflicts.push(rel.clone());
            }
        }
        if !conflicts.is_empty() {
            conflicts.sort();
            conflicts.dedup();
            return Err(UpdateRefused::Conflicts(conflicts));
        }
        let lane = namespace(&refs.namespace)?;
        // Removals first: they make way.
        let mut order: Vec<&PathBuf> = plan.keys().collect();
        order.sort_by_key(|rel| plan[*rel].after.is_some());
        if order.is_empty() {
            return Ok(Imported {
                user: Some(theirs),
                revision: None,
                stopped: None,
            });
        }
        // Committed before anything is written, after each change: if they
        // can't be, nothing is written, and however far writing gets, its
        // commit is there.
        let changes: Vec<_> = (order.iter())
            .map(|rel| (worktree.workdir().join(rel), plan[*rel].after.clone()))
            .collect();
        let message = format!("r{k}");
        let mut made: Vec<FrozenRevision> = (worktree
            .commit_entries(&lane, k, &ours, &changes, &message)?)
        .into_iter()
        .map(|made| FrozenRevision {
            k,
            commit: made.commit,
            tree: made.tree,
            imported: true,
        })
        .collect();
        // The agent may have written meanwhile.
        if worktree.worktree_tree()? != tree {
            return Err(UpdateRefused::Changed);
        }
        for (done, rel) in order.iter().enumerate() {
            import_step(ImportStep::Write(rel));
            if let Err(error) = held.make(&worktree, rel, &plan[*rel]) {
                if done == 0 {
                    return Err(error);
                }
                return Ok(Imported {
                    user: None,
                    revision: Some(made.swap_remove(done - 1)),
                    stopped: Some(Box::new(error)),
                });
            }
        }
        Ok(Imported {
            user: Some(theirs),
            revision: made.pop(),
            stopped: None,
        })
    }

    /// The newest revision if it has hunks undecided: not an imported one,
    /// which has none, and one never projected has all of its.
    fn newest_undecided(&self) -> Option<u32> {
        let newest = self.refs.revisions.last().filter(|held| !held.imported)?;
        let decided = (self.ledger.revisions.get(&newest.k))
            .is_some_and(|files| !files.iter().any(|file| file.change.undecided()));
        (!decided).then_some(newest.k)
    }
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
    /// Who waits for a worktree's freezes to be in, by namespace: dropped,
    /// which tells them, once none runs or is to run.
    waiting: BTreeMap<String, Vec<oneshot::Sender<()>>>,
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
            waiting: BTreeMap::new(),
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
            user: None,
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
    /// a turn end while one runs freezes again once it is in (the task
    /// done when that is), and one while the worktree is being made, once
    /// it is made.
    pub(crate) fn end_worktree_turn(&mut self, id: LaneId, cx: &mut Context<Self>) -> Task<()> {
        let mut running_one = None;
        let asked = self.lanes.update(cx, |store, _| {
            if let Some((_, asked)) = store.worktree_jobs.making.get_mut(&id) {
                *asked = true;
                return None;
            }
            let refs = store.worktree(id)?.refs.clone();
            match store.worktree_jobs.freezing.entry(refs.namespace.clone()) {
                Entry::Occupied(mut running) => {
                    running.get_mut().1 = true;
                    let (done, wait) = oneshot::channel();
                    let waiting = store.worktree_jobs.waiting.entry(refs.namespace);
                    waiting.or_default().push(done);
                    running_one = Some(wait);
                    None
                }
                Entry::Vacant(free) => {
                    let ticket = ticket();
                    free.insert((ticket, false));
                    Some((refs, ticket))
                }
            }
        });
        if let Some(wait) = running_one {
            return cx.spawn(async move |_, _| {
                wait.await.ok();
            });
        }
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
            let again = current
                .then(|| freezing.remove(namespace))
                .flatten()
                .map(|(_, again)| again);
            if again == Some(false) {
                store.worktree_jobs.waiting.remove(namespace);
            }
            again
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
        // Not `Changeset::is_resolved`: a revision whose hunks all came
        // stale has them still to reject.
        if self.undecided_in(id, k, cx) {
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

    /// Whether lane `id`'s revision `k` has hunks undecided.
    fn undecided_in(&self, id: LaneId, k: u32, cx: &gpui::App) -> bool {
        (self.lanes.read(cx).worktree(id)).is_some_and(|worktree| worktree.undecided().contains(&k))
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
        let mut held = self.lanes.read(cx).turn_ids(id);
        held.extend(
            (self.ai_changes.as_ref())
                .filter(|state| state.lane == Some(id))
                .map(|state| state.changeset.turn_id().to_owned()),
        );
        let editors = self.file_editors(cx);
        let mut made = Made::lending(self.lane_buffers(cx));
        let turns: Vec<(u32, Changeset)> = with_editors(&editors, &mut made, cx, |set| {
            (read.iter())
                .filter(|(k, _)| !held.contains(&turn_id(id, *k)))
                .map(|(k, files)| (*k, worktree.project(*k, files, set, origin.clone())))
                .collect()
        });
        let undecided = worktree.undecided();
        self.lanes.update(cx, |store, _| {
            store.set_worktree(worktree);
            for (k, changeset) in turns {
                if undecided.contains(&k) {
                    store.keep_changeset(id, changeset);
                }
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

    /// The lane a lane command is for: `asked`, else the active terminal's,
    /// else the first worktree lane waiting for review, else working, else
    /// any.
    pub(crate) fn target_lane(&self, asked: Option<LaneId>, cx: &App) -> Option<LaneId> {
        let store = self.lanes.read(cx);
        if let Some(id) = asked.or_else(|| self.terminal().read(cx).active_lane()) {
            return store.lane(id).map(|lane| lane.id);
        }
        let mut lanes: Vec<_> = (store.worktrees())
            .filter_map(|worktree| store.lane(worktree.lane))
            .collect();
        lanes.sort_by_key(|lane| match lane.state {
            LaneState::PendingReview => (0, lane.id),
            LaneState::Working => (1, lane.id),
            _ => (2, lane.id),
        });
        lanes.first().map(|lane| lane.id)
    }

    /// The lane the running command is for: the one its `lane` argument
    /// numbers, else [`Workbench::target_lane`]'s. With none, a toast says
    /// so.
    fn command_lane(&self, cx: &mut App) -> Option<LaneId> {
        let asked = kiln::current_invocation(cx).and_then(|invocation| {
            let number = invocation.args.get(verbatim!("lane"))?.as_i64()?;
            LaneId::from_number(u32::try_from(number).ok()?)
        });
        let lane = self.target_lane(asked, cx);
        if lane.is_none() {
            toast::show(cx, Toast::info(tr!("workbench-lane-none")));
        }
        lane
    }

    /// `agent.review_lane`: ends the lane's turn, freezing its worktree if
    /// it has one, then shows its work ([`Workbench::review_lane`]).
    pub(crate) fn review_lane_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.command_lane(cx) else {
            return;
        };
        let frozen = self.end_worktree_turn(id, cx);
        cx.spawn_in(window, async move |this, cx| {
            frozen.await;
            this.update_in(cx, |workbench, window, cx| {
                workbench.review_lane(id, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// `agent.update_lane`: [`Workbench::bring_into_lane`], its refusal a
    /// toast.
    pub(crate) fn update_lane_command(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.command_lane(cx) else {
            return;
        };
        let updated = self.bring_into_lane(id, cx);
        cx.spawn(async move |_, cx| {
            let toast = match updated.await {
                Ok(()) => Toast::info(tr!("workbench-lane-updated", lane = id.get())),
                Err(refused) => Toast::error(refused.message()),
            };
            cx.update(|cx| toast::show(cx, toast));
        })
        .detach();
    }

    /// Brings the user's saved tree into worktree lane `id`
    /// ([`LaneWorktree::import`]), in the background, holding the lane's
    /// freezes meanwhile. Refused while the newest revision has hunks
    /// undecided.
    pub(crate) fn bring_into_lane(
        &mut self,
        id: LaneId,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), UpdateRefused>> {
        // What was decided in an editor is in the ledger first.
        self.sync_lanes(cx);
        let Some((root, grant)) = self.lane_git(cx) else {
            return Task::ready(Err(UpdateRefused::Busy));
        };
        let claimed = self.lanes.update(cx, |store, _| {
            if store.worktree_jobs.making.contains_key(&id) {
                return Err(UpdateRefused::Busy);
            }
            let worktree = store.worktree(id).ok_or(UpdateRefused::NoWorktree)?;
            if let Some(k) = worktree.newest_undecided() {
                return Err(UpdateRefused::Undecided(k));
            }
            let refs = worktree.refs.clone();
            match store.worktree_jobs.freezing.entry(refs.namespace.clone()) {
                Entry::Occupied(_) => Err(UpdateRefused::Busy),
                Entry::Vacant(free) => {
                    let ticket = ticket();
                    free.insert((ticket, false));
                    Ok((refs, ticket))
                }
            }
        });
        let (refs, ticket) = match claimed {
            Ok(claimed) => claimed,
            Err(refused) => return Task::ready(Err(refused)),
        };
        let namespace = refs.namespace.clone();
        let newest = refs.revisions.last().map(|revision| revision.k);
        let imported =
            cx.background_spawn(async move { LaneWorktree::import(&refs, &root, &grant) });
        cx.spawn(async move |this, cx| {
            let imported = imported.await;
            let (result, again) = this
                .update(cx, |workbench, cx| {
                    let Some(again) = workbench.freeze_done(&namespace, ticket, cx) else {
                        return (Err(UpdateRefused::Busy), false);
                    };
                    if !workbench.worktree_is(id, &namespace, newest, cx) {
                        return (Err(UpdateRefused::NoWorktree), again);
                    }
                    let result = imported.and_then(|imported| workbench.imported(id, imported, cx));
                    (result, again)
                })
                .map_err(|_| UpdateRefused::NoWorktree)?;
            if again {
                let next = this.update(cx, |workbench, cx| workbench.end_worktree_turn(id, cx));
                if let Ok(next) = next {
                    next.await;
                }
            }
            result
        })
    }

    /// Takes what Update lane brought into lane `id`'s worktree.
    fn imported(
        &mut self,
        id: LaneId,
        imported: Imported,
        cx: &mut Context<Self>,
    ) -> Result<(), UpdateRefused> {
        let stopped = (imported.stopped).map_or(Ok(()), |why| Err(UpdateRefused::Partly(why)));
        let Some(mut worktree) = self.lanes.read(cx).worktree(id).cloned() else {
            return stopped;
        };
        worktree.refs.user = imported.user.or(worktree.refs.user);
        let tree = (imported.revision.as_ref()).map(|held| TreeId(held.tree.as_str().into()));
        if let Some(revision) = imported.revision {
            worktree.push(revision);
        }
        let working =
            (self.lanes.read(cx).lane(id)).is_some_and(|lane| lane.state == LaneState::Working);
        self.lanes.update(cx, |store, cx| {
            store.set_worktree(worktree);
            cx.notify();
        });
        // A lane working goes on working: no turn of its ended.
        if let Some(tree) = tree.filter(|_| !working) {
            self.lane_frozen(id, tree, cx);
        }
        stopped
    }

    /// Terminal lane `id`'s terminal closed or its process exited: its
    /// worktree, still the one whose refs are `namespace`, is frozen, and
    /// the lane ends.
    pub(crate) fn end_lane_terminal(
        &mut self,
        id: LaneId,
        namespace: String,
        cx: &mut Context<Self>,
    ) {
        let same = move |workbench: &Workbench, cx: &App| {
            (workbench.lanes.read(cx).worktree(id))
                .is_some_and(|worktree| worktree.refs.namespace == namespace)
        };
        if !same(self, cx) {
            return;
        }
        let frozen = self.end_worktree_turn(id, cx);
        cx.spawn(async move |this, cx| {
            frozen.await;
            this.update(cx, |workbench, cx| {
                if same(workbench, cx) {
                    workbench.lane_turn(id, LaneEvent::Ended, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Watches lane `id`'s worktree at `path` while the task lives: after
    /// events there, gathered for [`WATCH_DEBOUNCE`], its tree is checked
    /// ([`Workbench::check_lane_tree`]).
    pub(crate) fn watch_lane_worktree(
        &self,
        id: LaneId,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let (changed, changes) = async_channel::bounded(1);
        let watcher = cx.background_spawn(async move {
            ProjectWatcher::new(&path, move |_| {
                // One waiting says there were changes as well as more.
                changed.try_send(()).ok();
            })
        });
        cx.spawn(async move |this, cx| {
            let _watcher = match watcher.await {
                Ok(watcher) => watcher,
                Err(error) => return log::warn!("lane {}: not watched: {error}", id.get()),
            };
            loop {
                // At first too: what was written before the watch.
                let check = this.update(cx, |workbench, cx| workbench.check_lane_tree(id, cx));
                let Ok(check) = check else {
                    return;
                };
                check.await;
                if changes.recv().await.is_err() {
                    return;
                }
                cx.background_executor().timer(WATCH_DEBOUNCE).await;
                changes.try_recv().ok();
            }
        })
    }

    /// The worktree watcher's debounced check: if lane `id`'s live tree no
    /// longer equals its newest revision's, the agent wrote again, and its
    /// next turn starts ([`fe_editor::lane::Lane::observe_tree`]). One
    /// asked while it is being frozen or updated checks once that is in: a
    /// write since the snapshot may bring no other event. Only if it is
    /// still the worktree and revision it read.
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
            return self.check_after_freezes(id, namespace, cx);
        }
        let generation = self.lanes.read(cx).worktree_jobs.generation;
        let live = cx.background_spawn(async move { LaneWorktree::live_tree(&refs, &grant) });
        cx.spawn(async move |this, cx| {
            let Ok(live) = live.await else {
                return;
            };
            let later = this.update(cx, |workbench, cx| {
                if freezing(workbench, &namespace, cx) {
                    return Some(workbench.check_after_freezes(id, namespace, cx));
                }
                if workbench.lanes.read(cx).worktree_jobs.generation != generation
                    || !workbench.worktree_is(id, &namespace, newest, cx)
                {
                    return None;
                }
                workbench.lanes.update(cx, |store, cx| {
                    if store.observe_tree(id, &TreeId(live.into())) == Some(LaneState::Working) {
                        cx.notify();
                    }
                });
                None
            });
            if let Ok(Some(later)) = later {
                later.await;
            }
        })
    }

    /// [`Workbench::check_lane_tree`] once the freezes of the worktree whose
    /// refs are `namespace` are in.
    fn check_after_freezes(
        &mut self,
        id: LaneId,
        namespace: String,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let wait = self.lanes.update(cx, |store, _| {
            let (done, wait) = oneshot::channel();
            (store.worktree_jobs.waiting.entry(namespace))
                .or_default()
                .push(done);
            wait
        });
        cx.spawn(async move |this, cx| {
            wait.await.ok();
            if let Ok(check) = this.update(cx, |workbench, cx| workbench.check_lane_tree(id, cx)) {
                check.await;
            }
        })
    }
}

#[cfg(test)]
#[path = "lane_worktree_tests.rs"]
mod lane_worktree_tests;

#[cfg(test)]
#[path = "lane_terminal_tests.rs"]
mod lane_terminal_tests;
