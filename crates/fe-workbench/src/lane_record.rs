//! Who owns a root's lanes, and the lane record that outlives the window
//! (docs/designs/agent-lanes.md § Where the state lives, § Detached hunks,
//! § New and deleted files).
//!
//! - **One owner per root.** [`LaneOwners`], a global keyed by canonical
//!   root, gives a root's lanes to the first window of this process to
//!   claim them. For other processes the owner also holds `lanes.lock`, an
//!   advisory file lock in `<state_dir>/lanes/<layout_key(root)>/`, taken
//!   and given back by the [`RecordWorker`] in its queue, so every save the
//!   owner asked for runs while it holds the lock: another process finding
//!   it held, or a window promoted to owner when trust comes, keeps the
//!   window's own store instead. The owner's
//!   [`LaneStore`](crate::lanes::LaneStore) reads and writes the record; any
//!   other window on the root keeps a window-local store, lane 1 only and
//!   never written, and is refused new lanes ([`Refused::NotOwner`]).
//!   Closing the owner drops its store, and with it the claim, then (once
//!   its saves have run) the lock: the next window to claim the root takes
//!   them and restores the record. A window already open keeps its local
//!   store.
//! - **The record**: `lanes.json` beside the lock (each lane, whether it
//!   has accepted anything, a worktree lane's worktree and revisions'
//!   refs, and the next number), a worktree lane's decision ledger in
//!   `<lane>.ledger.json` (`lane_worktree.rs`), and `<lane>.patch.json`
//!   per lane with undecided work ([`LanePatch`]): a file's hunks with the
//!   whole base text they are ranges of, and whole-file operations with
//!   their texts and preconditions. Written atomically, 0600, by the owner
//!   after each change, through the [`RecordWorker`] in
//!   `chat_store_worker.rs`'s pattern: requests run in order off the UI
//!   thread, each checked against its folder's trust and the owner's claim
//!   as it runs. A record that can't be read whole is left as it is and
//!   read again at the next change, never written over.
//! - **Untrusted folders are memory-only**: no lock file and no record (the
//!   in-process claim still picks one owner), and no terminal lane, which
//!   needs a worktree on disk ([`Refused::Untrusted`]).
//! - **Restoring** reconciles every lane before anything reads it
//!   ([`fe_editor::lane::Lanes::restore`]). A whole-file operation's
//!   precondition is checked again against the file as it is now, its open
//!   buffer's text else the disk's ([`PatchChange::rechecked`]); a file's
//!   hunks stay detached until a buffer takes them, and come back through
//!   the placement rule of [`fe_editor::lane_project`]
//!   ([`PatchChange::restore`]), never searched for.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write as _},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, UNIX_EPOCH},
};

use fe_buffer::{BufferSnapshot, DetachedHunk, HunkStatus, HunkView, Origin, ProposedChange};
use fe_editor::{
    Counts, FilePrecondition, PreconditionCheck,
    lane::{Backing, Lane, LaneId, LaneKind, LaneState, TreeId},
    lane_project::Placement,
};
use fe_gpui::EditorView;
use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, Context, Entity, Global};
use kiln::core::platform;
use kiln_l10n::tr;
use serde::{Deserialize, Serialize};

use crate::{
    RootClosed, Workbench,
    lane_worktree::{LEDGER, Ledger, WorktreeRefs},
    workbench::RootChanged,
};

/// The record of a root's lanes.
pub(crate) const RECORD: &str = "lanes.json";
/// The advisory lock its owner holds.
pub(crate) const LOCK: &str = "lanes.lock";
/// A lane's undecided work: `<lane>.patch.json`.
const PATCH: &str = ".patch.json";
/// The record's format.
const VERSION: u32 = 1;

/// The state directory the lane records are kept in, when not fe-config's.
pub(crate) struct LaneStateDir(pub(crate) Option<PathBuf>);

impl Global for LaneStateDir {}

/// The state directory, unless set otherwise. Under test, none unless set,
/// so no test touches the user's.
fn state_dir(cx: &App) -> Option<PathBuf> {
    match cx.try_global::<LaneStateDir>() {
        Some(LaneStateDir(dir)) => dir.clone(),
        None if cfg!(test) => None,
        None => fe_config::paths::state_dir(),
    }
}

/// Where the record of the root at `canonical` is kept:
/// `<state_dir>/lanes/<layout_key>`.
pub(crate) fn record_dir(state_dir: &Path, canonical: &Path) -> PathBuf {
    let key = kiln::core::layout::layout_key(canonical);
    state_dir.join("lanes").join(key)
}

/// `root` with its symlinks resolved, or as it is if that fails.
fn canonical_root(root: &Path) -> PathBuf {
    dunce::canonicalize(root).unwrap_or_else(|_| root.to_owned())
}

/// Whether the app's decisions trust the folder at `canonical`.
fn decided_trusted(canonical: &Path, cx: &App) -> bool {
    kiln_shell::trust::decided(canonical, cx) == Some(true)
}

// --- Ownership -------------------------------------------------------------

/// Which window holds each root's lanes in this process, by canonical root.
/// A global; [`OwnerGuard`]s give their claims back when dropped.
#[derive(Clone, Default)]
pub(crate) struct LaneOwners(Rc<RefCell<Owners>>);

impl Global for LaneOwners {}

#[derive(Default)]
struct Owners {
    roots: HashMap<PathBuf, Holder>,
    next: u64,
}

struct Holder {
    claim: u64,
    window: Option<AnyWindowHandle>,
}

/// Who holds a root's lanes, as a refusal names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OwnedBy {
    /// Another window of this process.
    Window(Option<AnyWindowHandle>),
    /// Another process, holding `lanes.lock`.
    Process,
}

/// What claiming a root's lanes gave.
pub(crate) enum Claim {
    Owner(OwnerGuard),
    Local(OwnedBy),
}

/// A window's hold on a root's lanes, given back when dropped, as the
/// window's store is when it closes: the claim at once, the lock (if it was
/// asked for) once the saves queued before it have run.
pub(crate) struct OwnerGuard {
    owners: LaneOwners,
    root: PathBuf,
    claim: u64,
    /// The worker asked to take the lock in this folder, to give it back.
    lock: Option<(Arc<RecordWorker>, PathBuf)>,
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        self.let_go();
        let mut owners = self.owners.0.borrow_mut();
        if (owners.roots.get(&self.root)).is_some_and(|holder| holder.claim == self.claim) {
            owners.roots.remove(&self.root);
        }
    }
}

impl OwnerGuard {
    /// The canonical root it holds.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Its claim, which the worker holds the lock for.
    pub(crate) fn claim(&self) -> u64 {
        self.claim
    }

    pub(crate) fn owners(&self) -> &LaneOwners {
        &self.owners
    }

    /// Notes that `worker` is to take the lock in `dir` for it.
    pub(crate) fn hold(&mut self, worker: &Arc<RecordWorker>, dir: &Path) {
        self.lock = Some((worker.clone(), dir.to_owned()));
    }

    /// Gives the lock back, after whatever is queued for it.
    pub(crate) fn let_go(&mut self) {
        if let Some((worker, dir)) = self.lock.take() {
            worker.release(&dir, self.claim);
        }
    }
}

/// Takes the lock in `dir`, made 0600 if missing: `None` if another
/// process holds it.
fn take_lock(dir: &Path) -> io::Result<Option<File>> {
    platform::create_private_dir(dir)?;
    let lock = platform::private(OpenOptions::new().create(true).truncate(false).write(true))
        .open(dir.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

impl LaneOwners {
    /// The app's.
    pub(crate) fn of(cx: &mut App) -> LaneOwners {
        cx.default_global::<LaneOwners>().clone()
    }

    /// Claims the lanes of the root at `canonical` for `window`: its
    /// owner's in this process unless another window holds them.
    pub(crate) fn claim(&self, canonical: &Path, window: Option<AnyWindowHandle>) -> Claim {
        let mut owners = self.0.borrow_mut();
        if let Some(holder) = owners.roots.get(canonical) {
            return Claim::Local(OwnedBy::Window(holder.window));
        }
        owners.next += 1;
        let claim = owners.next;
        owners
            .roots
            .insert(canonical.to_owned(), Holder { claim, window });
        Claim::Owner(OwnerGuard {
            owners: self.clone(),
            root: canonical.to_owned(),
            claim,
            lock: None,
        })
    }

    /// Who holds the root at `canonical`'s lanes now, for a window that
    /// found them held by `found` when it claimed them: the window holding
    /// them in this process, else the other process that did, else an
    /// unknown window (the owner has closed; the next window to open the
    /// root takes them).
    pub(crate) fn owned_by(&self, canonical: &Path, found: OwnedBy) -> OwnedBy {
        match self.0.borrow().roots.get(canonical) {
            Some(holder) => OwnedBy::Window(holder.window),
            None if found == OwnedBy::Process => OwnedBy::Process,
            None => OwnedBy::Window(None),
        }
    }

    /// The window holding the root at `canonical`'s lanes, if any does.
    #[cfg(test)]
    pub(crate) fn owner(&self, canonical: &Path) -> Option<Option<AnyWindowHandle>> {
        (self.0.borrow().roots.get(canonical)).map(|holder| holder.window)
    }
}

/// Why a lane wasn't opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The root's lanes are another window's or process's.
    NotOwner(OwnedBy),
    /// A lane with a worktree, in a folder not trusted.
    Untrusted,
    /// Another lane of the agent holds the session.
    SessionTaken,
    /// Every lane number is spent.
    Exhausted,
    /// The folder's lock is being taken, or couldn't be: until it is held
    /// another process may hold the root's lanes.
    Pending,
    /// The window gave the lock back when the folder's trust went, and
    /// writes nothing for it until it opens the folder again.
    Reopen,
}

impl Refused {
    /// The toast's text: for another window's lanes, it names that window
    /// by the file it shows, as its title does.
    #[allow(dead_code)] // `lane.open` and New agent terminal (cards 19, 20) toast it.
    pub(crate) fn message(&self, cx: &mut App) -> String {
        match self {
            Refused::NotOwner(OwnedBy::Window(window)) => {
                match window.and_then(|window| shown_file(window, cx)) {
                    Some(file) => tr!("workbench-lane-refused-window", file = file),
                    None => tr!("workbench-lane-refused-other-window"),
                }
            }
            Refused::NotOwner(OwnedBy::Process) => tr!("workbench-lane-refused-process"),
            Refused::Untrusted => tr!("workbench-lane-refused-untrusted"),
            Refused::SessionTaken => tr!("workbench-lane-refused-session"),
            Refused::Exhausted => tr!("workbench-lane-refused-exhausted"),
            Refused::Pending => tr!("workbench-lane-refused-pending"),
            Refused::Reopen => tr!("workbench-lane-refused-reopen"),
        }
        .to_string()
    }
}

/// The name of the file `window`'s workbench shows, if it shows one.
fn shown_file(window: AnyWindowHandle, cx: &mut App) -> Option<String> {
    let shown = window.update(cx, |_, window, cx| {
        let workbench = window.root::<Workbench>().flatten()?;
        let editor = workbench.read(cx).active_editor(cx)?;
        let path = editor.read(cx).model().path()?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    });
    shown.ok().flatten()
}

// --- The record --------------------------------------------------------------

/// A root's lanes as saved: each lane, the next number, each lane's
/// undecided work, and the lanes that have accepted anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LaneRecord {
    pub(crate) lanes: Vec<Lane>,
    /// `None`: every number spent.
    pub(crate) next: Option<u32>,
    pub(crate) patches: BTreeMap<LaneId, LanePatch>,
    /// The lanes with a hunk accepted since their turn started with nothing
    /// pending, so that deciding the rest picks Accepted, not Rejected:
    /// accepted hunks aren't in their patches.
    pub(crate) accepted: BTreeSet<LaneId>,
    /// Each worktree lane's worktree and revisions (in `lanes.json`) and
    /// decision ledger (`<lane>.ledger.json`): its pending work, rebuilt
    /// from them, not from a patch.
    pub(crate) worktrees: BTreeMap<LaneId, (WorktreeRefs, Ledger)>,
    /// Cleared lanes' worktrees and refs not removed yet (in
    /// `lanes.json`): removed when the record is next held.
    pub(crate) cleared: Vec<WorktreeRefs>,
}

/// One lane's undecided work, as `<lane>.patch.json` holds it: by file, in
/// the order it was gathered.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LanePatch {
    pub(crate) files: Vec<PatchFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PatchFile {
    pub(crate) path: PathBuf,
    pub(crate) change: PatchChange,
}

/// A file's undecided work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum PatchChange {
    /// Hunks over `base`, the buffer's whole text their ranges are in (when
    /// they were detached), in text order.
    Hunks { base: String, hunks: Vec<SavedHunk> },
    /// A new file's whole text; the path must not exist.
    New { text: String, stale: bool },
    /// A deletion; the file's text must still be `expected`.
    Deleted { expected: String, stale: bool },
}

/// An undecided hunk: its range in its base, its texts, and whether it was
/// stale (it stays so).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedHunk {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) old_text: String,
    pub(crate) new_text: String,
    pub(crate) stale: bool,
}

/// A file as a whole-file precondition finds it now.
pub(crate) use fe_editor::changeset::FileNow;

impl LanePatch {
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Its undecided hunks, each whole-file operation one.
    pub(crate) fn undecided(&self) -> usize {
        (self.files.iter())
            .map(|file| {
                let counts = file.change.counts();
                counts.pending + counts.stale
            })
            .sum()
    }

    /// The paths of its whole-file operations.
    pub(crate) fn op_paths(&self) -> impl Iterator<Item = &Path> {
        (self.files.iter())
            .filter(|file| !matches!(file.change, PatchChange::Hunks { .. }))
            .map(|file| file.path.as_path())
    }

    /// Checks each whole-file operation again against the file as `now`
    /// finds it ([`PatchChange::rechecked`]): one whose precondition broke
    /// is stale.
    pub(crate) fn recheck(&mut self, mut now: impl FnMut(&Path) -> FileNow) {
        for file in &mut self.files {
            if !matches!(file.change, PatchChange::Hunks { .. }) {
                file.change = file.change.clone().rechecked(&now(&file.path));
            }
        }
    }
}

impl PatchChange {
    /// `proposal`'s undecided hunks (pending, and stale until rejected) as
    /// they stand in `snapshot`, with its text as their base; `None` if it
    /// has none.
    pub(crate) fn detach(proposal: &ProposedChange, snapshot: &BufferSnapshot) -> Option<Self> {
        Self::from_hunks(&snapshot.text().to_string(), &proposal.hunks(snapshot))
    }

    /// The undecided ones of `hunks` (pending, and stale until rejected),
    /// whose ranges are in `base`, with it as their base; `None` if none is.
    pub(crate) fn from_hunks(base: &str, hunks: &[HunkView]) -> Option<Self> {
        let hunks: Vec<SavedHunk> = (hunks.iter())
            .filter(|hunk| matches!(hunk.status, HunkStatus::Pending | HunkStatus::Stale))
            .map(|hunk| SavedHunk {
                start: hunk.range.start,
                end: hunk.range.end,
                old_text: hunk.old_text.to_string(),
                new_text: hunk.new_text.to_string(),
                stale: hunk.status == HunkStatus::Stale,
            })
            .collect();
        (!hunks.is_empty()).then(|| PatchChange::Hunks {
            base: base.to_owned(),
            hunks,
        })
    }

    /// Its hunks' counts, a whole-file operation one hunk.
    pub(crate) fn counts(&self) -> Counts {
        let one = |stale: bool| Counts {
            hunks: 1,
            pending: usize::from(!stale),
            stale: usize::from(stale),
            ..Counts::default()
        };
        match self {
            PatchChange::Hunks { hunks, .. } => {
                let stale = hunks.iter().filter(|hunk| hunk.stale).count();
                Counts {
                    hunks: hunks.len(),
                    pending: hunks.len() - stale,
                    stale,
                    ..Counts::default()
                }
            }
            PatchChange::New { stale, .. } | PatchChange::Deleted { stale, .. } => one(*stale),
        }
    }

    /// A whole-file operation's precondition; `None` for hunks.
    pub(crate) fn precondition(&self) -> Option<FilePrecondition> {
        match self {
            PatchChange::Hunks { .. } => None,
            PatchChange::New { .. } => Some(FilePrecondition::Absent),
            PatchChange::Deleted { expected, .. } => {
                Some(FilePrecondition::Text(expected.as_str().into()))
            }
        }
    }

    /// A whole-file operation checked against the file as it is `now`:
    /// itself while its precondition holds, and stale once it doesn't (or
    /// the file can't be read to tell). One saved stale stays stale. A
    /// deletion of a file already gone stays as it is: accepting it changes
    /// nothing and decides it, and until then a buffer for the path that
    /// comes later (a hot-exit backup restored after the record) is still
    /// checked. Hunks come back as they are.
    pub(crate) fn rechecked(self, now: &FileNow) -> Self {
        let broke = self
            .precondition()
            .is_some_and(|held| now.check(&held) == PreconditionCheck::Stale);
        match self {
            change @ PatchChange::Hunks { .. } => change,
            PatchChange::New { text, stale } => PatchChange::New {
                text,
                stale: stale || broke,
            },
            PatchChange::Deleted { expected, stale } => PatchChange::Deleted {
                expected,
                stale: stale || broke,
            },
        }
    }

    /// Saved hunks as a proposal over `current`, the text as it is now (the
    /// open buffer's, or the file's), under `origin`; `None` for a
    /// whole-file operation. One buffer per path (card 8) restores a
    /// closed file's hunks through it.
    ///
    /// This is [`fe_editor::lane_project`]'s projection with the saved base
    /// as base and the saved hunks as its base→lane hunks: each is placed
    /// only where [`Placement`] (the rule of § Detached hunks) puts its
    /// saved range, its old text checked against the base, and is stale for
    /// good otherwise, as is one saved stale. The hunks aren't found again
    /// by diffing the base with their result, which would let the diff's
    /// alignment choose where a repeated text goes.
    pub(crate) fn restore(
        &self,
        current: &BufferSnapshot,
        origin: Origin,
    ) -> Option<ProposedChange> {
        let PatchChange::Hunks { base, hunks } = self else {
            return None;
        };
        let now = current.text().to_string();
        let placement = Placement::new(base, &now);
        let mut hunks: Vec<&SavedHunk> = hunks.iter().collect();
        hunks.sort_by_key(|hunk| (hunk.start, hunk.end));
        let mut placed_end = 0;
        let detached = (hunks.into_iter())
            .map(|hunk| {
                let held =
                    !hunk.stale && base.get(hunk.start..hunk.end) == Some(hunk.old_text.as_str());
                let at = held
                    .then(|| placement.place(hunk.start..hunk.end))
                    .flatten()
                    // Saved hunks never overlap; a record that says they do
                    // is stale there rather than refused.
                    .filter(|at| at.start >= placed_end);
                if let Some(at) = &at {
                    placed_end = at.end;
                }
                DetachedHunk {
                    stale: at.is_none(),
                    at,
                    old_text: hunk.old_text.as_str().into(),
                    new_text: hunk.new_text.as_str().into(),
                }
            })
            .collect();
        Some(
            ProposedChange::from_detached(current, detached, origin)
                .expect("a placed hunk's window, and so its old text, is unchanged in current"),
        )
    }
}

/// `lanes.json` as written.
#[derive(Serialize, Deserialize)]
struct RecordFile {
    version: u32,
    next: Option<u32>,
    lanes: Vec<SavedLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cleared: Vec<WorktreeRefs>,
}

#[derive(Serialize, Deserialize)]
struct SavedLane {
    id: u32,
    name: String,
    agent: String,
    sessions: Vec<String>,
    kind: SavedKind,
    backing: SavedBacking,
    state: SavedState,
    /// Milliseconds since the Unix epoch.
    started: u64,
    /// A worktree lane's newest revision's tree.
    revision: Option<String>,
    /// Whether it has accepted a hunk ([`LaneRecord::accepted`]).
    #[serde(default)]
    accepted: bool,
    /// A worktree lane's worktree and revisions' refs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worktree: Option<WorktreeRefs>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedKind {
    Chat,
    External { host: String },
    Worktree,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedBacking {
    Shared,
    Worktree,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedState {
    Working,
    PendingReview,
    Accepted,
    Rejected,
    Abandoned,
}

impl SavedLane {
    fn new(lane: &Lane, accepted: bool, worktree: Option<WorktreeRefs>) -> Self {
        SavedLane {
            id: lane.id.get(),
            name: lane.name.to_string(),
            agent: lane.agent.to_string(),
            sessions: lane.sessions.iter().map(|s| s.to_string()).collect(),
            kind: match &lane.kind {
                LaneKind::Chat => SavedKind::Chat,
                LaneKind::External { host } => SavedKind::External {
                    host: host.to_string(),
                },
                LaneKind::Worktree => SavedKind::Worktree,
            },
            backing: match lane.backing {
                Backing::Shared => SavedBacking::Shared,
                Backing::Worktree => SavedBacking::Worktree,
            },
            state: match lane.state {
                LaneState::Working => SavedState::Working,
                LaneState::PendingReview => SavedState::PendingReview,
                LaneState::Accepted => SavedState::Accepted,
                LaneState::Rejected => SavedState::Rejected,
                LaneState::Abandoned => SavedState::Abandoned,
            },
            started: (lane.started.duration_since(UNIX_EPOCH)).map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            }),
            revision: lane.revision.as_ref().map(|tree| tree.0.to_string()),
            accepted,
            worktree,
        }
    }

    /// The lane, as saved (reconciled when restored); `None` for lane 0.
    fn into_lane(self) -> Option<Lane> {
        Some(Lane {
            id: LaneId::from_number(self.id)?,
            name: self.name.into(),
            agent: self.agent.into(),
            sessions: self.sessions.into_iter().map(Into::into).collect(),
            kind: match self.kind {
                SavedKind::Chat => LaneKind::Chat,
                SavedKind::External { host } => LaneKind::External { host: host.into() },
                SavedKind::Worktree => LaneKind::Worktree,
            },
            backing: match self.backing {
                SavedBacking::Shared => Backing::Shared,
                SavedBacking::Worktree => Backing::Worktree,
            },
            state: match self.state {
                SavedState::Working => LaneState::Working,
                SavedState::PendingReview => LaneState::PendingReview,
                SavedState::Accepted => LaneState::Accepted,
                SavedState::Rejected => LaneState::Rejected,
                SavedState::Abandoned => LaneState::Abandoned,
            },
            started: UNIX_EPOCH + Duration::from_millis(self.started),
            revision: self.revision.map(|tree| TreeId(tree.into())),
            pending: 0,
        })
    }
}

fn patch_file(dir: &Path, id: LaneId) -> PathBuf {
    dir.join(format!("{}{PATCH}", id.get()))
}

fn ledger_file(dir: &Path, id: LaneId) -> PathBuf {
    dir.join(format!("{}{LEDGER}", id.get()))
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

/// Writes `bytes` to `path` through a temporary beside it and a rename,
/// 0600, the directory made 0700 first.
fn write_private(dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    platform::create_private_dir(dir)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}", std::process::id()));
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = platform::private(OpenOptions::new().write(true).create(true).truncate(true))
        .open(&tmp)
        .and_then(|mut out| {
            out.write_all(bytes)?;
            out.sync_all()
        });
    if let Err(error) = written {
        fs::remove_file(&tmp).ok();
        return Err(error);
    }
    platform::replace_file(&tmp, path)?;
    platform::sync_dir(dir)
}

/// Writes `record` into `dir`: each lane's patch, a patch no longer held
/// removed, then `lanes.json`.
pub(crate) fn write_record(dir: &Path, record: &LaneRecord) -> io::Result<()> {
    for (id, patch) in &record.patches {
        if !patch.is_empty() {
            let bytes = serde_json::to_vec(patch).map_err(invalid)?;
            write_private(dir, &patch_file(dir, *id), &bytes)?;
        }
    }
    for (id, (_, ledger)) in &record.worktrees {
        let bytes = serde_json::to_vec(ledger).map_err(invalid)?;
        write_private(dir, &ledger_file(dir, *id), &bytes)?;
    }
    let lane_of = |name: &str, suffix: &str| {
        let id = name
            .strip_suffix(suffix)
            .and_then(|id| id.parse::<u32>().ok());
        id.and_then(LaneId::from_number)
    };
    let held = |name: &str| {
        let patch = lane_of(name, PATCH).is_some_and(|id| {
            record
                .patches
                .get(&id)
                .is_some_and(|patch| !patch.is_empty())
        });
        let ledger = lane_of(name, LEDGER).is_some_and(|id| record.worktrees.contains_key(&id));
        patch || ledger
    };
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if (name.ends_with(PATCH) || name.ends_with(LEDGER)) && !held(&name) {
                fs::remove_file(entry.path()).ok();
            }
        }
    }
    let file = RecordFile {
        version: VERSION,
        next: record.next,
        lanes: (record.lanes.iter())
            .map(|lane| {
                let worktree = record.worktrees.get(&lane.id).map(|(refs, _)| refs.clone());
                SavedLane::new(lane, record.accepted.contains(&lane.id), worktree)
            })
            .collect(),
        cleared: record.cleared.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&file).map_err(invalid)?;
    write_private(dir, &dir.join(RECORD), &bytes)
}

/// Reads the record in `dir`: `None` if there is none. A record or patch
/// that can't be read whole, or a record of another version, is an error,
/// so nothing is written over it.
pub(crate) fn read_record(dir: &Path) -> io::Result<Option<LaneRecord>> {
    let path = dir.join(RECORD);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let file: RecordFile = serde_json::from_slice(&bytes).map_err(invalid)?;
    if file.version != VERSION {
        return Err(invalid(format!("{} {}", RECORD, file.version)));
    }
    let mut accepted = BTreeSet::new();
    let mut lanes = Vec::new();
    let mut refs = BTreeMap::new();
    for mut saved in file.lanes {
        let was_accepted = saved.accepted;
        let worktree = saved.worktree.take();
        let Some(lane) = saved.into_lane() else {
            continue;
        };
        if was_accepted {
            accepted.insert(lane.id);
        }
        if let Some(worktree) = worktree {
            refs.insert(lane.id, worktree);
        }
        lanes.push(lane);
    }
    let mut worktrees = BTreeMap::new();
    for (id, refs) in refs {
        let ledger = match fs::read(ledger_file(dir, id)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(invalid)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ledger::default(),
            Err(error) => return Err(error),
        };
        worktrees.insert(id, (refs, ledger));
    }
    let mut patches = BTreeMap::new();
    for lane in &lanes {
        let bytes = match fs::read(patch_file(dir, lane.id)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let patch: LanePatch = serde_json::from_slice(&bytes).map_err(invalid)?;
        if !patch.is_empty() {
            patches.insert(lane.id, patch);
        }
    }
    Ok(Some(LaneRecord {
        lanes,
        next: file.next,
        patches,
        accepted,
        worktrees,
        cleared: file.cleared,
    }))
}

/// A file as a whole-file precondition finds it on disk.
/// Absent only when nothing is at the path at all: a dangling symlink is
/// there, though reading it finds nothing.
pub(crate) fn disk_now(path: &Path) -> FileNow {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes).map_or(FileNow::Unknown, FileNow::Text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => FileNow::Absent,
            _ => FileNow::Unknown,
        },
        Err(_) => FileNow::Unknown,
    }
}

/// The text of each of `paths` an open editor holds.
pub(crate) fn open_texts(
    editors: &[Entity<EditorView>],
    paths: &HashSet<PathBuf>,
    cx: &App,
) -> HashMap<PathBuf, String> {
    let mut texts = HashMap::new();
    if paths.is_empty() {
        return texts;
    }
    for editor in editors {
        let model = editor.read(cx).model();
        if let Some(path) = model.path().filter(|path| paths.contains(*path)) {
            texts
                .entry(path.to_owned())
                .or_insert_with(|| model.buffer().text().to_string());
        }
    }
    texts
}

// --- The worker ----------------------------------------------------------------

/// Permission to use a record's folder, as of one generation of its trust,
/// for one owner's claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordToken {
    dir: PathBuf,
    generation: u64,
    claim: u64,
}

/// Why a request wasn't done.
#[derive(Debug)]
pub(crate) enum RecordError {
    /// The folder's trust changed after the request was made.
    Stale,
    /// The worker was shut down.
    Closed,
    /// The record couldn't be read or written.
    Io(io::Error),
    /// The lock couldn't be made or taken.
    Lock(io::Error),
}

/// What taking a folder's lock found.
#[derive(Debug)]
pub(crate) enum Taken {
    /// Another process holds it.
    Busy,
    /// The claim holds it; the record, if it was asked for.
    Held(Option<Loaded>),
}

/// A record read back, with each of its whole-file operations' files as
/// the disk has them.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub(crate) record: Option<LaneRecord>,
    pub(crate) disk: HashMap<PathBuf, FileNow>,
}

type Job = Box<dyn FnOnce(&Shared) + Send>;

#[derive(Default)]
struct Queue {
    jobs: std::collections::VecDeque<Job>,
    closed: bool,
}

/// A record folder's trust, followed from its root's decision.
struct Authority {
    root: PathBuf,
    trusted: bool,
    generation: u64,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    authority: Mutex<HashMap<PathBuf, Authority>>,
    /// Each folder's lock, and the claim holding it.
    locks: Mutex<HashMap<PathBuf, (u64, File)>>,
    /// Each folder's newest save: an older one still queued is skipped.
    newest: Mutex<HashMap<PathBuf, u64>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shared {
    fn allows(&self, token: &RecordToken) -> bool {
        (lock(&self.authority).get(&token.dir))
            .is_some_and(|held| held.trusted && held.generation == token.generation)
    }

    fn holds(&self, token: &RecordToken) -> bool {
        (lock(&self.locks).get(&token.dir)).is_some_and(|(claim, _)| *claim == token.claim)
    }
}

/// The app's one lane-record worker: every read and write of a record, and
/// taking and giving back its lock, goes through it, in the order asked,
/// each checked against its folder's trust and the claim holding the lock
/// as it runs, not as it was queued. Under test its queue is run by hand
/// ([`RecordWorker::run_pending`]).
pub(crate) struct RecordWorker {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
    manual: bool,
    saves: AtomicU64,
}

#[derive(Clone)]
pub(crate) struct RecordWorkerHandle(pub(crate) Arc<RecordWorker>);

impl Global for RecordWorkerHandle {}

impl RecordWorker {
    fn new(manual: bool) -> Arc<RecordWorker> {
        let shared = Arc::new(Shared::default());
        let thread = (!manual).then(|| {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("lane-record".into())
                .spawn(move || {
                    loop {
                        let job = {
                            let mut queue = lock(&shared.queue);
                            loop {
                                if let Some(job) = queue.jobs.pop_front() {
                                    break Some(job);
                                }
                                if queue.closed {
                                    break None;
                                }
                                queue = (shared.ready.wait(queue))
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                            }
                        };
                        match job {
                            Some(job) => job(&shared),
                            None => return,
                        }
                    }
                })
                .expect("the lane record thread starts")
        });
        Arc::new(RecordWorker {
            shared,
            thread: Mutex::new(thread),
            manual,
            saves: AtomicU64::new(0),
        })
    }

    /// The app's worker, made on first use and joined at quit. Under test it
    /// is the by-hand kind.
    pub(crate) fn of(cx: &mut App) -> Arc<RecordWorker> {
        if let Some(RecordWorkerHandle(worker)) = cx.try_global::<RecordWorkerHandle>() {
            return worker.clone();
        }
        let worker = RecordWorker::new(cfg!(test));
        cx.set_global(RecordWorkerHandle(worker.clone()));
        let quitting = worker.clone();
        // Every window makes the worker, so it stops in the quit itself: a
        // background task joining its thread left the other quit hooks'
        // work, hot exit's backups among them, unrun.
        cx.on_app_quit(move |_| {
            quitting.shutdown();
            async {}
        })
        .detach();
        worker
    }

    /// Sets whether the record folder `dir`, of the root at `root`, is
    /// trusted: a change bumps its generation, so what was asked before it
    /// is refused.
    pub(crate) fn set_trusted(&self, dir: &Path, root: &Path, trusted: bool) {
        let mut authority = lock(&self.shared.authority);
        let held = authority.entry(dir.to_owned()).or_insert(Authority {
            root: root.to_owned(),
            trusted: !trusted,
            generation: 0,
        });
        if held.trusted != trusted {
            held.trusted = trusted;
            held.generation += 1;
        }
    }

    /// Sets every folder's trust from its root's decision, `trusted_of`,
    /// whether or not any window shows that root now.
    pub(crate) fn refresh(&self, trusted_of: impl Fn(&Path) -> bool) {
        let mut authority = lock(&self.shared.authority);
        for held in authority.values_mut() {
            let trusted = trusted_of(&held.root);
            if held.trusted != trusted {
                held.trusted = trusted;
                held.generation += 1;
            }
        }
    }

    /// A token for `dir` under `claim` as it stands, if it is trusted.
    pub(crate) fn token(&self, dir: &Path, claim: u64) -> Option<RecordToken> {
        let authority = lock(&self.shared.authority);
        let held = authority.get(dir).filter(|held| held.trusted)?;
        Some(RecordToken {
            dir: dir.to_owned(),
            generation: held.generation,
            claim,
        })
    }

    fn submit(&self, job: Job) -> bool {
        let mut queue = lock(&self.shared.queue);
        if queue.closed {
            return false;
        }
        queue.jobs.push_back(job);
        self.shared.ready.notify_one();
        true
    }

    /// Takes the lock under `token`'s claim, after everything queued before
    /// (another claim's saves and its giving the lock back), then, with
    /// `read`, reads the record and its whole-file operations' files.
    pub(crate) fn take(
        &self,
        token: RecordToken,
        read: bool,
    ) -> impl Future<Output = Result<Taken, RecordError>> + use<> {
        let (tx, rx) = oneshot::channel();
        self.submit(Box::new(move |shared| {
            tx.send(take_and_read(shared, &token, read)).ok();
        }));
        async move { rx.await.unwrap_or(Err(RecordError::Closed)) }
    }

    /// Writes `record` under `token`, unless a newer save of its folder is
    /// queued behind it. Nothing depends on the caller once it is queued.
    pub(crate) fn save(&self, token: RecordToken, record: LaneRecord) {
        self.queue_save(token, record, None);
    }

    /// Writes `record` under `token` in its turn, even with a newer save
    /// queued behind it (which may yet be refused), and says whether it is
    /// on disk: for what may only start once it is.
    pub(crate) fn persist(
        &self,
        token: RecordToken,
        record: LaneRecord,
    ) -> impl Future<Output = Result<(), RecordError>> + use<> {
        let (tx, rx) = oneshot::channel();
        self.queue_save(token, record, Some(tx));
        async move { rx.await.unwrap_or(Err(RecordError::Closed)) }
    }

    /// [`RecordWorker::save`]'s job, and with `reply`
    /// [`RecordWorker::persist`]'s.
    fn queue_save(
        &self,
        token: RecordToken,
        record: LaneRecord,
        reply: Option<oneshot::Sender<Result<(), RecordError>>>,
    ) {
        let seq = 1 + self.saves.fetch_add(1, Ordering::SeqCst);
        lock(&self.shared.newest).insert(token.dir.clone(), seq);
        self.submit(Box::new(move |shared| {
            let newest = lock(&shared.newest).get(&token.dir) == Some(&seq);
            if !newest && reply.is_none() {
                return;
            }
            let written = if shared.allows(&token) && shared.holds(&token) {
                write_record(&token.dir, &record).map_err(RecordError::Io)
            } else {
                Err(RecordError::Stale)
            };
            if let Err(RecordError::Io(error)) = &written {
                log::warn!("lanes: {}: {error}", token.dir.display());
            }
            if let Some(reply) = reply {
                reply.send(written).ok();
            }
        }));
    }

    /// Gives back `claim`'s lock in `dir`, after what is queued before.
    pub(crate) fn release(&self, dir: &Path, claim: u64) {
        let dir = dir.to_owned();
        // A worker shut down has let every lock go already.
        self.submit(Box::new(move |shared| {
            let mut locks = lock(&shared.locks);
            if locks.get(&dir).is_some_and(|(held, _)| *held == claim) {
                locks.remove(&dir);
            }
        }));
    }

    /// Runs what is queued, in order. For the by-hand worker.
    pub(crate) fn run_pending(&self) -> usize {
        let mut ran = 0;
        loop {
            let job = lock(&self.shared.queue).jobs.pop_front();
            let Some(job) = job else {
                return ran;
            };
            job(&self.shared);
            ran += 1;
        }
    }

    /// Runs everything accepted, then stops; later requests are refused,
    /// and the locks go.
    pub(crate) fn shutdown(&self) {
        lock(&self.shared.queue).closed = true;
        self.shared.ready.notify_all();
        if self.manual {
            self.run_pending();
        }
        if let Some(thread) = lock(&self.thread).take() {
            thread.join().ok();
        }
        lock(&self.shared.locks).clear();
    }
}

/// [`RecordWorker::take`]'s job.
fn take_and_read(shared: &Shared, token: &RecordToken, read: bool) -> Result<Taken, RecordError> {
    if !shared.allows(token) {
        return Err(RecordError::Stale);
    }
    {
        let mut locks = lock(&shared.locks);
        match locks.get(&token.dir) {
            Some((claim, _)) if *claim == token.claim => {}
            // Another claim of this process: its giving back is queued
            // after this, so it is still the owner.
            Some(_) => return Ok(Taken::Busy),
            None => match take_lock(&token.dir).map_err(RecordError::Lock)? {
                Some(file) => {
                    locks.insert(token.dir.clone(), (token.claim, file));
                }
                None => return Ok(Taken::Busy),
            },
        }
    }
    if !read {
        return Ok(Taken::Held(None));
    }
    let record = read_record(&token.dir).map_err(RecordError::Io)?;
    let paths: HashSet<PathBuf> = (record.iter())
        .flat_map(|record| record.patches.values())
        .flat_map(LanePatch::op_paths)
        .map(Path::to_owned)
        .collect();
    let disk = (paths.into_iter())
        .map(|path| {
            let now = disk_now(&path);
            (path, now)
        })
        .collect();
    // What was read for trust that went meanwhile isn't handed back.
    if !shared.allows(token) {
        return Err(RecordError::Stale);
    }
    Ok(Taken::Held(Some(Loaded { record, disk })))
}

// --- The workbench's claim ---------------------------------------------------

/// Claims each workbench's lanes as it opens, again when its root changes,
/// and follows the folders' trust.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        // With the AI features off nothing claims a lane: no lock, no
        // record, no observer. The store stays, empty.
        if !crate::ai_features::enabled(cx) {
            return;
        }
        let handle = window.map(|window| window.window_handle());
        workbench
            .lanes
            .update(cx, |store, _| store.set_window(handle));
        let this = cx.entity();
        cx.subscribe(&this, |workbench, _, _: &RootChanged, cx| {
            workbench.claim_lanes(cx)
        })
        .detach();
        // Close Folder leaves no root: its lock and record go with it.
        cx.subscribe(&this, |workbench, _, _: &RootClosed, cx| {
            workbench.claim_lanes(cx)
        })
        .detach();
        // The owner writes the record after each change to its lanes: a
        // proposal, a decision, a turn, a lane opened or cleared.
        let lanes = workbench.lanes.clone();
        cx.observe(&lanes, |workbench, _, cx| workbench.save_lanes(cx))
            .detach();
        kiln_shell::trust::observe(cx, |workbench, cx| {
            // Every folder the worker knows follows the decisions, shown in
            // a window or not.
            let worker = RecordWorker::of(cx);
            {
                let cx: &App = cx;
                worker.refresh(|root| decided_trusted(root, cx));
            }
            workbench.claim_lanes(cx);
        })
        .detach();
        workbench.claim_lanes(cx);
    })
    .detach();
}

/// Where a root's record is, and whether it may be written: what a claim
/// is made with.
pub(crate) struct ClaimFor {
    /// The canonical root; `None` for a window with no folder.
    pub(crate) root: Option<PathBuf>,
    /// Whether the root is trusted.
    pub(crate) trusted: bool,
    /// Its record's folder, if the folder is trusted and there is a state
    /// directory.
    pub(crate) dir: Option<PathBuf>,
    /// The lanes the store held when its root was left, if it was still
    /// waiting for the worker's answer then.
    pub(crate) departing: Option<LaneRecord>,
}

/// A request to take a folder's lock, and with `read` its record, as load
/// `load`.
pub(crate) struct Take {
    pub(crate) token: RecordToken,
    pub(crate) load: u64,
    /// The owner's claim it was asked for, so a reply after the claim
    /// changed is dropped.
    pub(crate) claim: u64,
    pub(crate) read: bool,
}

impl Workbench {
    /// Claims the lanes of the workbench's root, or follows a change of its
    /// trust: the owner takes the lock and reads the record through the
    /// worker, and restores it into its store. Leaving a root writes its
    /// record a last time, and the new root's lanes start afresh.
    pub(crate) fn claim_lanes(&mut self, cx: &mut Context<Self>) {
        let root = self.root().map(canonical_root);
        let trusted = (root.as_deref()).is_some_and(|root| decided_trusted(root, cx));
        let state = state_dir(cx);
        let dir = (root.as_deref())
            .zip(state.as_deref())
            .filter(|_| trusted)
            .map(|(root, state)| record_dir(state, root));
        let leaving =
            (self.lanes.read(cx).claimed_root()).is_some_and(|held| Some(held) != root.as_deref());
        let mut departing = None;
        if leaving {
            self.save_lanes(cx);
            if self.lanes.read(cx).is_taking() {
                departing = Some(self.lane_record(cx));
            }
            // The shown turn was the old root's chat's.
            if let Some(state) = self.ai_changes.as_mut() {
                state.lane = None;
            }
        }
        let owners = LaneOwners::of(cx);
        let worker = RecordWorker::of(cx);
        let claim = ClaimFor {
            root,
            trusted,
            dir,
            departing,
        };
        let take = (self.lanes).update(cx, |store, cx| {
            let take = store.claim_root(claim, &owners, &worker);
            cx.notify();
            take
        });
        if let Some(take) = take {
            self.start_take(take, cx);
        }
    }

    /// Has the worker take the lock (and read the record) for `take`.
    fn start_take(&mut self, take: Take, cx: &mut Context<Self>) {
        let reply = RecordWorker::of(cx).take(take.token, take.read);
        let (load, claim) = (take.load, take.claim);
        cx.spawn(async move |this, cx| {
            let taken = reply.await;
            this.update(cx, |workbench, cx| workbench.took(load, claim, taken, cx))
                .ok();
        })
        .detach();
    }

    /// The lock taken for load `load`, and the record read: each whole-file
    /// operation checked against its open buffer, else the disk, and the
    /// record restored into the store if it still waits for it, then
    /// written again as the store holds it.
    fn took(
        &mut self,
        load: u64,
        claim: u64,
        taken: Result<Taken, RecordError>,
        cx: &mut Context<Self>,
    ) {
        if let Err(RecordError::Io(error) | RecordError::Lock(error)) = &taken {
            log::warn!("lanes: {error}");
        }
        let paths: HashSet<PathBuf> = match &taken {
            Ok(Taken::Held(Some(Loaded {
                record: Some(record),
                ..
            }))) => (record.patches.values())
                .flat_map(LanePatch::op_paths)
                .map(Path::to_owned)
                .collect(),
            _ => HashSet::new(),
        };
        let editors = self.open_editors(cx);
        let open = open_texts(&editors, &paths, cx);
        let (held, returned) = (self.lanes).update(cx, |store, cx| {
            if store.is_departing(load, claim) {
                return (false, store.departed(load, claim, taken, &open));
            }
            let held = store.taken(load, claim, taken, &open);
            // A failed take changes nothing shown, and notifying would ask
            // for it again at once.
            if held || store.is_local() {
                cx.notify();
            }
            (held, false)
        });
        if returned {
            // The window came back to the root before its old claim was
            // answered: it claims it now that the claim's gone.
            self.claim_lanes(cx);
        } else if held {
            self.sync_lanes(cx);
            self.restore_lane_worktrees(cx);
        }
    }

    /// Writes the record as the store holds it, if this window owns the
    /// root's lanes, the folder is trusted and its record has been read;
    /// reads it again first if that failed.
    pub(crate) fn save_lanes(&mut self, cx: &mut Context<Self>) {
        if let Some(take) = self.lanes.update(cx, |store, _| store.retry()) {
            return self.start_take(take, cx);
        }
        let Some(token) = self.lanes.read(cx).record_token() else {
            return;
        };
        let record = self.lane_record(cx);
        RecordWorker::of(cx).save(token, record);
        self.clear_lane_worktrees(cx);
    }
}

#[cfg(test)]
#[path = "lane_record_tests.rs"]
pub(crate) mod lane_record_tests;
