//! The window's lanes (docs/designs/agent-lanes.md): the headless
//! [`Lanes`] and each lane's undecided work ([`LaneWork`]), in a
//! [`LaneStore`], an entity on the [`Workbench`].
//!
//! Lane 1 is the chat, as it works today (§ Today's chat agent):
//! [`LaneStore::new`] makes it first, `LaneKind::Chat`, agent
//! `fastedit.chat`, named `Chat`, Accepted until the first send. Each
//! `chat.propose_edit` and `chat.review_changes` claims its chat's session
//! in it before proposing, so every chat is lane 1. Its work is:
//!
//! - **The turn the AI Changes panel shows** (`Workbench::ai_changes`,
//!   which the panel is a view of): the newest, unless Review brought an
//!   older one back. [`LaneStore::set_changeset`] gives the panel a newer
//!   turn and keeps the one it replaces in [`LaneWork`] while it has
//!   undecided hunks: still on its editors, still counted. So does a
//!   refactor preview taking the panel, which is no lane's.
//! - **Apply's proposals**, loose ([`LaneStore::adopt`]), each held by its
//!   editor too.
//! - **The API chats' own proposals** the shown turn doesn't hold
//!   (`Workbench::chat_work`): a tool turn's not yet handed in, and those
//!   of a review the panel gave back to the chat, read from its
//!   `ChatProposals` ([`LaneStore::follow_chat`]) each time they're counted
//!   or recorded. A chat replaced is held until nothing of it is left to
//!   decide; what left its work accepted is settled once.
//!
//! Review ([`Workbench::review_lane`]) shows the first of a lane's work it
//! can: work whose tab was closed is followed to its file opened again, and
//! work that can't be shown is passed over for the next. A worktree lane's
//! turn the panel shows still has its decisions read into the lane's ledger
//! (`lane_worktree.rs`), and is recorded as that, not as a patch.
//!
//! The workbench counts a lane's hunks ([`Workbench::sync_lanes`]) whenever
//! the AI Changes panel is listed again and as the open editors'
//! [`ProposalEvent`]s come, and moves its state by the lifecycle table
//! ([`LaneState::next`]): the last hunk decided ends a review, hunks added
//! outside a turn (Apply or Review Changes on a finished reply) start one.
//! A send starts lane 1's turn and the reply finishing, failing or being
//! stopped ends it ([`Workbench::lane_turn`]). A proposal leaves
//! `LaneWork` once its last hunk is decided, an older turn once its
//! changeset is.
//!
//! The store is its root's lanes' owner or the window's own
//! (`lane_record.rs`, § Where the state lives). The owner's lanes and
//! their undecided work are written to the lane record after each change
//! ([`Workbench::save_lanes`]) and restored from it, work no buffer holds
//! yet kept detached ([`LaneWork`]'s `detached`) and counted. Another
//! window on the root has lane 1 only, never written, shown as `lane 1
//! (this window)`, and is refused new lanes ([`LaneStore::open_lane`]).

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use fe_buffer::{BufferId, BufferSnapshot, HunkStatus, Origin, ProposedChange};
use fe_editor::{
    BufferSet, Changeset, ChangesetError, Counts, DetachedHunks, EditorModel, FileEntry,
    lane::{
        Backing, Hunks, Lane, LaneCounts, LaneEvent, LaneId, LaneKind, LaneState, Lanes, TreeId,
    },
};
use fe_gpui::{EditorView, ProposalEvent};
use gpui::{AnyWindowHandle, App, Context, Entity, EntityId, Focusable as _, Subscription, Window};
use kiln_l10n::tr;

use crate::{
    Workbench,
    agent_tools::{ChatProposals, ChatWork},
    ai_changes_buffers::{Made, with_editors},
    ai_changes_panel::{AiChanges, Returned},
    dock::DockOp,
    lane_buffers::SharedLaneBuffers,
    lane_record::{
        Claim, ClaimFor, FileNow, LaneOwners, LanePatch, LaneRecord, Loaded, OwnedBy, OwnerGuard,
        PatchChange, PatchFile, RecordError, RecordToken, RecordWorker, Refused, Take, Taken,
        open_texts,
    },
    lane_worktree::{self, LaneWorktree, Ledger, WorktreeRefs},
    workbench::toast::{self, Toast},
};

/// Lane 1's name.
const CHAT_NAME: &str = "Chat";

/// Lane 1, the chat's.
pub(crate) fn chat_lane() -> LaneId {
    LaneId::from_number(1).expect("1 is a lane number")
}

/// One of a lane's proposals made outside a turn's changeset (Apply's),
/// held by its editor too.
struct Loose {
    buffer: BufferId,
    /// The file it's for; `None` for an untitled buffer.
    path: Option<PathBuf>,
    proposal: Rc<RefCell<ProposedChange>>,
    /// Its undecided hunks, with its buffer's text as base, once the last
    /// editor of the buffer closed (`lane_buffers.rs`): the proposal is
    /// made again from them on the file's next buffer.
    detached: Option<DetachedHunks>,
    /// The buffer's text and the proposal over it, as last counted with the
    /// buffer open: what Review makes the proposal again from once no
    /// editor holds the buffer.
    saved: Option<(BufferSnapshot, ProposedChange)>,
}

/// One file's pending hunks, or one loose proposal's, that Review can try
/// to show.
enum Target {
    /// A file of the turn `turn`, shown or kept.
    File {
        turn: String,
        path: PathBuf,
    },
    Loose(Rc<RefCell<ProposedChange>>),
}

/// How Review can show a [`Target`] now.
enum Reach {
    /// In this editor, which holds its buffer.
    Editor(Entity<EditorView>, Rc<RefCell<ProposedChange>>),
    /// A turn's new file, which only the AI Changes panel reviews.
    NewFile,
    /// Its file isn't open: opened, its hunks may be followed there.
    Closed(PathBuf),
    /// Not at all.
    No,
}

/// A lane's undecided work, wherever it shows (§ What a lane owns).
#[derive(Default)]
pub(crate) struct LaneWork {
    /// Each turn's changeset not yet resolved but the one the AI Changes
    /// panel shows, in the order they left the panel.
    turns: Vec<AiChanges>,
    /// Proposals made outside a turn, until their last hunk is decided.
    loose: Vec<Loose>,
    /// Whether accepted hunks left the work, with the proposal or turn
    /// they were in, since a turn last started with nothing pending: with
    /// the accepted hunks still held, what Accepted or Rejected is chosen
    /// by. A revert can't reach them there, so they stay accepted.
    settled: bool,
    /// The files whose accepted hunks left the work with their proposal
    /// or turn: the lane wrote them.
    written: BTreeSet<PathBuf>,
    /// Each file's counts, as last counted: every turn's and loose
    /// proposal's, the shown turn's too.
    files: Vec<(PathBuf, Counts)>,
    /// Stale hunks not yet rejected, as last counted.
    conflicts: usize,
    /// Work restored from the lane record that no buffer holds yet: a
    /// file's hunks with their base, and whole-file operations with their
    /// preconditions checked again. Counted, and written back as it is.
    detached: Vec<PatchFile>,
}

impl LaneWork {
    fn is_empty(&self) -> bool {
        self.turns.is_empty() && self.loose.is_empty() && self.detached.is_empty()
    }
}

/// A lane as the panels that list lanes read it: the Agents panel, and
/// the Changes panel (a later card).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LaneSummary {
    pub(crate) id: LaneId,
    pub(crate) name: Arc<str>,
    pub(crate) state: LaneState,
    /// Its undecided hunks, pending and stale, as last counted.
    pub(crate) pending: usize,
    /// The files it has proposed to, with their hunks' counts.
    pub(crate) files: Vec<(PathBuf, Counts)>,
    /// Stale hunks not yet rejected.
    pub(crate) conflicts: usize,
}

/// A lane's state and pending count, and its work's files, conflicts and
/// files written, as its readers see them.
type Shown = (
    Option<(LaneState, usize)>,
    Option<(Vec<(PathBuf, Counts)>, usize, BTreeSet<PathBuf>)>,
);

/// What counting a lane's hunks found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Each file's counts, in the order first met.
    pub(crate) files: Vec<(PathBuf, Counts)>,
    /// Undecided hunks: pending, and stale until rejected.
    pub(crate) pending: usize,
    pub(crate) accepted: usize,
    pub(crate) stale: usize,
    /// Whether accepted hunks left the work as it was counted.
    pub(crate) settled: bool,
    /// The files of those, where they have one.
    pub(crate) written: Vec<PathBuf>,
}

impl Tally {
    /// Adds `counts`, for `path` if the hunks have one.
    fn add(&mut self, path: Option<&PathBuf>, counts: Counts) {
        self.pending += counts.pending + counts.stale;
        self.accepted += counts.accepted;
        self.stale += counts.stale;
        let Some(path) = path else {
            return;
        };
        match self.files.iter_mut().find(|(held, _)| held == path) {
            Some((_, held)) => {
                held.hunks += counts.hunks;
                held.pending += counts.pending;
                held.accepted += counts.accepted;
                held.rejected += counts.rejected;
                held.stale += counts.stale;
            }
            None => self.files.push((path.clone(), counts)),
        }
    }

    fn add_entries(&mut self, entries: &[FileEntry]) {
        for entry in entries {
            self.add(Some(&entry.path), entry.counts);
        }
    }

    /// Notes that work with `counts` (`path`'s) left the lane's work,
    /// decided.
    fn settle(&mut self, path: Option<&PathBuf>, counts: Counts) {
        if counts.accepted == 0 {
            return;
        }
        self.settled = true;
        if let Some(path) = path.filter(|path| !self.written.contains(path)) {
            self.written.push(path.clone());
        }
    }
}

/// `proposal`'s hunks recorded undecided: pending, or stale until
/// rejected.
fn undecided(proposal: &ProposedChange) -> usize {
    proposal.status_count(HunkStatus::Pending) + proposal.status_count(HunkStatus::Stale)
}

/// Whether `entries` have nothing left to decide.
fn resolved(entries: &[FileEntry]) -> bool {
    (entries.iter()).all(|entry| entry.counts.pending == 0 && entry.counts.stale == 0)
}

/// `proposal`'s counts: read against `buffer` if it's at hand, so a hunk
/// gone stale counts so, else as last recorded.
pub(crate) fn proposal_counts(
    proposal: &ProposedChange,
    buffer: Option<&mut fe_buffer::Buffer>,
) -> Counts {
    if let Some(buffer) = buffer {
        let mut counts = Counts::default();
        for hunk in proposal.hunks(buffer.current()) {
            counts.hunks += 1;
            match hunk.status {
                HunkStatus::Pending => counts.pending += 1,
                HunkStatus::Accepted => counts.accepted += 1,
                HunkStatus::Rejected => counts.rejected += 1,
                HunkStatus::Stale => counts.stale += 1,
            }
        }
        return counts;
    }
    Counts {
        hunks: proposal.hunk_count(),
        pending: proposal.status_count(HunkStatus::Pending),
        accepted: proposal.status_count(HunkStatus::Accepted),
        rejected: proposal.status_count(HunkStatus::Rejected),
        stale: proposal.status_count(HunkStatus::Stale),
    }
}

/// `record` with lane 1 the chat: a record without it, or with another
/// lane numbered 1, gets the chat there.
fn normalized(record: Vec<Lane>) -> Vec<Lane> {
    let chat = chat_lane();
    let mut record: Vec<Lane> = (record.into_iter())
        .filter(|lane| lane.id != chat || lane.kind == LaneKind::Chat)
        .collect();
    if record.iter().all(|lane| lane.id != chat) {
        record.insert(0, LaneStore::chat(SystemTime::now()));
    }
    record
}

/// Whether `a` and `b` are one lane: the same number, agent and start, to
/// the record's millisecond.
fn same_lane(a: &Lane, b: &Lane) -> bool {
    let millis = |lane: &Lane| {
        (lane.started.duration_since(UNIX_EPOCH)).map_or(0, |since| since.as_millis())
    };
    a.id == b.id && a.agent == b.agent && millis(a) == millis(b)
}

/// The window's lanes and their work.
pub(crate) struct LaneStore {
    lanes: Lanes,
    work: BTreeMap<LaneId, LaneWork>,
    /// The one buffer of each file the lanes use (`lane_buffers.rs`).
    buffers: SharedLaneBuffers,
    /// The open editors whose proposal events count the lanes again, and
    /// the diff views' working sides whose edits do (a tab's are the
    /// workbench's to follow).
    followed: HashMap<EntityId, Vec<Subscription>>,
    /// To the pane reading a file Review is opening.
    opening: Option<Subscription>,
    /// Whose the root's lanes are.
    owner: Ownership,
    /// Whether the root's record has been read (or found missing) and taken
    /// in: it is read once per root.
    adopted: bool,
    /// The window it is in, as a refusal in another names it.
    window: Option<AnyWindowHandle>,
    /// Requests to take the lock, so a reply to an older one is dropped.
    loads: u64,
    /// Roots left while the worker was still taking their lock and reading
    /// their record, each kept until it answers.
    departing: Vec<Departing>,
    /// The API chats' proposals, the current chat's last: lane 1's work
    /// holds those the AI Changes panel doesn't ([`Workbench::chat_work`]).
    /// A chat replaced stays until nothing of it is left to decide, settle
    /// or show.
    chats: Vec<Rc<RefCell<ChatProposals>>>,
    /// The API chats' proposals not handed in yet whose file's last editor
    /// closed, with their file's key and their hunks then: made again on
    /// the file's next buffer, as a lane's made outside a turn are.
    chat_detached: Vec<(Rc<RefCell<ProposedChange>>, PathBuf, DetachedHunks)>,
    /// Each worktree lane's worktree, revisions and decision ledger
    /// (`lane_worktree.rs`): its work persists as those, not as a patch.
    worktrees: BTreeMap<LaneId, LaneWorktree>,
    /// The worktree lanes' work in the background, and cleared lanes'
    /// worktrees until removed.
    pub(crate) worktree_jobs: lane_worktree::Jobs,
}

/// A root left with its lock and record not yet answered: its claim, and
/// the lanes as they stood when it was left, to be saved into the record
/// read once the worker answers.
struct Departing {
    guard: OwnerGuard,
    dir: PathBuf,
    worker: Arc<RecordWorker>,
    load: u64,
    snapshot: LaneRecord,
}

/// Whether a store holds its root's lanes (§ Where the state lives).
enum Ownership {
    /// No root claimed: a window with no folder, or one not yet claimed.
    /// Its lanes are kept in memory and nothing is refused.
    Unclaimed,
    /// This window's in this process: its claim, and the record it reads
    /// and writes while the folder is trusted and it holds the lock.
    Owner {
        guard: OwnerGuard,
        trusted: bool,
        record: Record,
    },
    /// Another window's or process's (`by`, when claimed): this store is
    /// the window's own, memory-only, and opens no lanes.
    Local {
        root: PathBuf,
        by: OwnedBy,
        owners: LaneOwners,
    },
}

/// The owner's record.
enum Record {
    /// Memory-only: the folder isn't trusted, or there is no state
    /// directory.
    Off,
    /// The lock (and the record, unless taken in already) asked for as
    /// load `load`: nothing is written until it comes.
    Taking {
        dir: PathBuf,
        worker: Arc<RecordWorker>,
        load: u64,
    },
    /// The lock held and the record taken in: written after each change.
    Held {
        dir: PathBuf,
        worker: Arc<RecordWorker>,
    },
    /// The lock held, but the record couldn't be read: nothing is written
    /// over it, and it is read again at the next change.
    Failed {
        dir: PathBuf,
        worker: Arc<RecordWorker>,
    },
    /// The lock couldn't be made or taken: no ownership is confirmed, so no
    /// lane opens; it is asked for again at the next change.
    Unlocked {
        dir: PathBuf,
        worker: Arc<RecordWorker>,
    },
    /// The lock was given back when trust went: another process may have
    /// owned the root since, so nothing is written for it again, nor any
    /// lane opened while it is trusted, until the window opens it again.
    Forfeited,
}

/// Each of `saved`'s whole-file operations checked against its open
/// buffer's text, else the disk's.
fn recheck_patches(
    saved: &mut LaneRecord,
    open: &HashMap<PathBuf, String>,
    disk: &HashMap<PathBuf, FileNow>,
) {
    for patch in saved.patches.values_mut() {
        patch.recheck(|path| match open.get(path) {
            Some(text) => FileNow::Text(text.clone()),
            None => disk.get(path).cloned().unwrap_or(FileNow::Unknown),
        });
    }
}

impl Default for LaneStore {
    fn default() -> Self {
        Self::new()
    }
}

impl LaneStore {
    /// A store with lane 1, the chat, made before anything else.
    pub(crate) fn new() -> Self {
        Self::restore(Vec::new(), Some(1))
    }

    /// The store of a saved record and its next number (`None`: every
    /// number spent), every lane reconciled before anything reads it. Lane
    /// 1 is always the chat: a record without it, or with another lane
    /// numbered 1, gets the chat there, and no other lane ever takes 1.
    pub(crate) fn restore(record: Vec<Lane>, next: Option<u32>) -> Self {
        let record = normalized(record);
        // Nothing is pending until the lanes' work is counted; a lane saved
        // as Accepted had one accepted.
        let lanes = Lanes::restore(record, next, |lane| {
            let hunks = Hunks {
                pending: 0,
                any_accepted: lane.state == LaneState::Accepted,
            };
            (hunks, None)
        });
        Self {
            lanes,
            work: BTreeMap::new(),
            buffers: SharedLaneBuffers::default(),
            followed: HashMap::new(),
            opening: None,
            owner: Ownership::Unclaimed,
            adopted: false,
            window: None,
            loads: 0,
            departing: Vec::new(),
            chats: Vec::new(),
            chat_detached: Vec::new(),
            worktrees: BTreeMap::new(),
            worktree_jobs: lane_worktree::Jobs::default(),
        }
    }

    /// The store of `record` (a lane record read back), every lane
    /// reconciled with its undecided work as pending, that work detached.
    #[cfg(test)]
    pub(crate) fn from_record(record: LaneRecord) -> Self {
        let mut store = Self::new();
        assert!(store.adopt_record(record));
        store
    }

    /// Takes in `record`, read back for this store's root: its lanes,
    /// reconciled, their undecided work detached, and whether each had
    /// accepted anything. The lanes already here keep their numbers, state
    /// and work (lane 1 too once it has been used): lanes opened while the
    /// folder wasn't trusted, or this window's own lanes when the record is
    /// read again after the lock was given back. A saved lane that is one
    /// of those (the same number, agent and start) is taken as it is here;
    /// another whose number one took is numbered after both. False, with
    /// nothing changed, if there aren't numbers enough for that: the record
    /// is then kept as it is.
    pub(crate) fn adopt_record(&mut self, record: LaneRecord) -> bool {
        let chat = chat_lane();
        let LaneRecord {
            lanes: saved,
            next,
            patches,
            accepted,
            worktrees,
            cleared,
        } = record;
        let saved = normalized(saved);
        let ours =
            |lane: &Lane| (self.lanes.get(lane.id)).is_some_and(|held| same_lane(held, lane));
        let chat_used = (self.lanes.get(chat)).is_some_and(|lane| {
            !lane.sessions.is_empty()
                || lane.state != LaneState::Accepted
                || self.work.get(&chat).is_some_and(|work| !work.is_empty())
                || saved
                    .iter()
                    .any(|saved| saved.id == chat && same_lane(lane, saved))
        });
        let live: Vec<Lane> = (self.lanes.iter())
            .filter(|lane| lane.id != chat || chat_used)
            .cloned()
            .collect();
        let held: BTreeSet<LaneId> = live.iter().map(|lane| lane.id).collect();
        // Past every number either side gave.
        let past = |next: Option<u32>, lanes: &[Lane]| {
            let top = lanes.iter().map(|lane| lane.id.get()).max().unwrap_or(0);
            next.map(|next| next.max(top.saturating_add(1)))
        };
        let mut next = match (past(next, &saved), past(self.lanes.next_number(), &live)) {
            (Some(saved), Some(live)) => Some(saved.max(live)),
            _ => None,
        };
        let moving = (saved.iter())
            .filter(|lane| lane.id != chat && held.contains(&lane.id) && !ours(lane))
            .count();
        let room = next.map_or(0, |next| u64::from(u32::MAX - next) + 1);
        if moving as u64 > room {
            log::warn!("lanes: no numbers left for {moving} saved lanes");
            return false;
        }
        // Each saved lane's number in the store; a lane here's own aren't.
        let mut numbered: BTreeMap<LaneId, LaneId> = BTreeMap::new();
        let mut lanes = live.clone();
        for mut lane in saved {
            if ours(&lane) && (lane.id != chat || chat_used) {
                continue;
            }
            if lane.id == chat {
                // The record's work for lane 1 stays lane 1's either way.
                numbered.insert(chat, chat);
                if !chat_used {
                    lanes.insert(0, lane);
                }
                continue;
            }
            let id = if held.contains(&lane.id) {
                let id = next.and_then(LaneId::from_number).expect("counted above");
                next = id.get().checked_add(1);
                id
            } else {
                lane.id
            };
            // A session a lane here holds is that lane's.
            lane.sessions.retain(|session| {
                (live.iter())
                    .all(|held| held.agent != lane.agent || !held.sessions.contains(session))
            });
            numbered.insert(lane.id, id);
            lane.id = id;
            lanes.push(lane);
        }
        let pending: HashMap<LaneId, usize> = (patches.iter())
            .map(|(id, patch)| (id, patch.undecided()))
            .chain((worktrees.iter()).map(|(id, (_, ledger))| (id, ledger.undecided())))
            .filter_map(|(id, pending)| Some((*numbered.get(id)?, pending)))
            .collect();
        let was_accepted: BTreeSet<LaneId> = (accepted.iter())
            .filter_map(|id| numbered.get(id).copied())
            .collect();
        let mut restored = Lanes::restore(lanes, next, |lane| {
            let hunks = Hunks {
                pending: pending.get(&lane.id).copied().unwrap_or(0),
                any_accepted: lane.state == LaneState::Accepted || was_accepted.contains(&lane.id),
            };
            (hunks, None)
        });
        // The lanes here as they were: a restart's reconciliation isn't
        // theirs.
        for lane in &live {
            if let Some(restored) = restored.get_mut(lane.id) {
                restored.state = lane.state;
                restored.pending = lane.pending;
            }
        }
        self.work.retain(|id, _| held.contains(id));
        for (id, patch) in patches {
            if let Some(id) = numbered.get(&id) {
                let work = self.work.entry(*id).or_default();
                work.detached.extend(patch.files);
            }
        }
        for id in was_accepted {
            self.work.entry(id).or_default().settled = true;
        }
        self.worktrees.retain(|id, _| held.contains(id));
        for (id, (refs, ledger)) in worktrees {
            if let Some(id) = numbered.get(&id) {
                (self.worktrees).insert(*id, LaneWorktree::restored(*id, refs, ledger));
            }
        }
        for refs in cleared {
            self.worktree_jobs.clear(refs);
        }
        self.lanes = restored;
        true
    }

    /// Keeps lane 1 alone, with its work, as the window's own store does:
    /// another window or process holds the root's lanes.
    fn keep_chat_only(&mut self) {
        let chat = chat_lane();
        let lane = self.lanes.get(chat).cloned();
        let mut lanes = Lanes::restore(lane.iter().cloned().collect(), Some(2), |_| {
            (Hunks::default(), None)
        });
        // As it was, not reconciled as a restart's.
        if let (Some(lane), Some(kept)) = (lane, lanes.get_mut(chat)) {
            *kept = lane;
        }
        self.lanes = lanes;
        self.work.retain(|id, _| *id == chat);
        self.worktrees.clear();
        self.worktree_jobs = lane_worktree::Jobs::default();
    }

    /// Lane 1 as made: Accepted, nothing pending, until the first send.
    fn chat(started: SystemTime) -> Lane {
        Lane {
            id: chat_lane(),
            name: CHAT_NAME.into(),
            agent: crate::chat_panel::AGENT.into(),
            sessions: Vec::new(),
            kind: LaneKind::Chat,
            backing: Backing::Shared,
            state: LaneState::Accepted,
            started,
            revision: None,
            pending: 0,
        }
    }

    #[allow(dead_code)] // The title bar (a later card) reads it.
    pub(crate) fn lanes(&self) -> &Lanes {
        &self.lanes
    }

    pub(crate) fn lane(&self, id: LaneId) -> Option<&Lane> {
        self.lanes.get(id)
    }

    /// The lane an edit of `origin` belongs to, if one claims it.
    pub(crate) fn lane_of(&self, origin: &Origin) -> Option<LaneId> {
        match origin {
            Origin::Ai { agent, session } => Some(self.lanes.lane_for(agent, session)?.id),
            _ => None,
        }
    }

    /// Adds `session` to lane `id`'s, as each chat does before it proposes.
    pub(crate) fn claim(&mut self, id: LaneId, session: Arc<str>) -> bool {
        self.lanes.claim(id, session)
    }

    /// Registers `proposal`, made outside a turn on `buffer` (`path`'s), as
    /// one of lane `id`'s, so it counts as pending until decided.
    pub(crate) fn adopt(
        &mut self,
        id: LaneId,
        buffer: BufferId,
        path: Option<PathBuf>,
        proposal: Rc<RefCell<ProposedChange>>,
    ) {
        if self.lanes.get(id).is_none() {
            return;
        }
        let work = self.work.entry(id).or_default();
        if (work.loose.iter()).any(|loose| Rc::ptr_eq(&loose.proposal, &proposal)) {
            return;
        }
        work.loose.push(Loose {
            buffer,
            path,
            proposal,
            saved: None,
            detached: None,
        });
    }

    /// Keeps `turn`, which the panel no longer shows, among its lane's
    /// work, after its other turns.
    fn keep_turn(&mut self, id: LaneId, turn: AiChanges) {
        if self.lanes.get(id).is_some() {
            self.work.entry(id).or_default().turns.push(turn);
        }
    }

    /// Keeps what `tally`, of work that left lane `id` decided or
    /// replaced, accepted: the lane wrote it.
    fn settle(&mut self, id: LaneId, tally: Tally) {
        if !tally.settled {
            return;
        }
        let work = self.work.entry(id).or_default();
        work.settled = true;
        work.written.extend(tally.written);
    }

    /// Whether any lane holds work outside the panel, the API chats' own
    /// too.
    pub(crate) fn has_work(&self) -> bool {
        self.work.values().any(|work| !work.is_empty())
            || (self.chats.iter()).any(|chat| chat.borrow().holds_lane_work())
    }

    /// Lane `id`'s count `tally`, moving its state: its last hunk decided,
    /// or hunks added once it was decided. Whether anything its readers
    /// see changed: its state, its pending count, its files, their counts,
    /// its conflicts or what it wrote.
    pub(crate) fn recount(&mut self, id: LaneId, tally: Tally) -> bool {
        let before = self.shown(id);
        let accepted = tally.accepted > 0;
        let work = self.work.entry(id).or_default();
        work.settled |= tally.settled;
        work.written.extend(tally.written);
        work.conflicts = tally.stale;
        work.files = tally.files;
        let hunks = Hunks {
            pending: tally.pending,
            any_accepted: accepted || work.settled,
        };
        if let Some(lane) = self.lanes.get_mut(id)
            && lane.apply(&LaneEvent::Decided, hunks).is_none()
            && hunks.pending > 0
        {
            lane.apply(&LaneEvent::HunksAdded, hunks);
        }
        self.shown(id) != before
    }

    /// What readers of lane `id` see.
    fn shown(&self, id: LaneId) -> Shown {
        let lane = self.lanes.get(id).map(|lane| (lane.state, lane.pending));
        let work = (self.work.get(&id))
            .map(|work| (work.files.clone(), work.conflicts, work.written.clone()));
        (lane, work)
    }

    /// Lane `id`'s turn starts or ends (`event`), its hunks counted as
    /// `tally`. A turn starting with nothing pending starts the choice
    /// between Accepted and Rejected afresh.
    pub(crate) fn turn(&mut self, id: LaneId, event: LaneEvent, tally: Tally) {
        let (pending, accepted) = (tally.pending, tally.accepted > 0);
        self.recount(id, tally);
        let work = self.work.entry(id).or_default();
        if event == LaneEvent::TurnStarted && pending == 0 {
            work.settled = false;
        }
        let hunks = Hunks {
            pending,
            any_accepted: accepted || work.settled,
        };
        self.lanes.apply(id, &event, hunks);
    }

    /// The title bar's and the rail's counts. An Abandoned lane counts in
    /// the rail only while it has hunks pending.
    pub(crate) fn counts(&self) -> LaneCounts {
        self.lanes.counts()
    }

    /// The rail's count: lanes with hunks pending, those Working among
    /// them ([`LaneCounts::pending`] holds both).
    pub(crate) fn rail_count(&self) -> usize {
        self.counts().pending
    }

    /// Every lane, in order of number, with its files as last counted.
    pub(crate) fn summaries(&self) -> Vec<LaneSummary> {
        (self.lanes.iter())
            .map(|lane| {
                let work = self.work.get(&lane.id);
                LaneSummary {
                    id: lane.id,
                    name: lane.name.clone(),
                    state: lane.state,
                    pending: lane.pending,
                    files: work.map(|work| work.files.clone()).unwrap_or_default(),
                    conflicts: work.map_or(0, |work| work.conflicts),
                }
            })
            .collect()
    }

    /// Removes lane `id` and its work: only one that has ended (Accepted,
    /// Rejected or Abandoned), never lane 1 ([`Lanes::clear`]). The caller
    /// rejects an Abandoned lane's hunks first, having asked
    /// ([`Workbench::reject_lane_work`]). Its number stays spent.
    pub(crate) fn clear(&mut self, id: LaneId) -> Option<Lane> {
        let lane = self.lanes.clear(id)?;
        self.work.remove(&id);
        // Its worktree and its revisions' refs go, and no other lane's:
        // kept in the record until they are removed
        // ([`Workbench::clear_lane_worktrees`]).
        if let Some(worktree) = self.worktrees.remove(&id) {
            self.worktree_jobs.clear(worktree.refs);
        }
        Some(lane)
    }

    /// Ends lane `id` (its worktree not made) and clears it, its number
    /// spent.
    pub(crate) fn end_and_clear(&mut self, id: LaneId) {
        self.lanes.apply(id, &LaneEvent::Ended, Hunks::default());
        self.clear(id);
    }

    /// Each file a lane wrote, with the lanes that did: accepted hunks in
    /// its work as last counted, and those that left it decided.
    #[allow(dead_code)] // The Agents panel, title bar and rail (later cards) read it.
    pub(crate) fn written_files(&self) -> HashMap<PathBuf, Vec<LaneId>> {
        let mut written: HashMap<PathBuf, Vec<LaneId>> = HashMap::new();
        for (id, work) in &self.work {
            let held = (work.files.iter())
                .filter(|(_, counts)| counts.accepted > 0)
                .map(|(path, _)| path);
            let paths: BTreeSet<&PathBuf> = held.chain(&work.written).collect();
            for path in paths {
                written.entry(path.clone()).or_default().push(*id);
            }
        }
        written
    }
}

/// Ownership and the record.
impl LaneStore {
    /// Notes the window the store is in.
    pub(crate) fn set_window(&mut self, window: Option<AnyWindowHandle>) {
        self.window = window;
    }

    /// The window the store is in.
    pub(crate) fn window(&self) -> Option<AnyWindowHandle> {
        self.window
    }

    /// The root whose lanes it holds, or holds its own store on.
    pub(crate) fn claimed_root(&self) -> Option<&Path> {
        match &self.owner {
            Ownership::Unclaimed => None,
            Ownership::Owner { guard, .. } => Some(guard.root()),
            Ownership::Local { root, .. } => Some(root),
        }
    }

    /// Claims the lanes of `claim`'s root, or follows a change of its trust.
    /// A store already holding that root's lanes, or the window's own store
    /// on it, keeps them. A new root gives the old one's claim back (the
    /// lock once its saves have run) and starts with lane 1 alone; a window
    /// that had no folder keeps what it had. When the lock is to be taken:
    /// the request, for [`LaneStore::taken`].
    pub(crate) fn claim_root(
        &mut self,
        claim: ClaimFor,
        owners: &LaneOwners,
        worker: &Arc<RecordWorker>,
    ) -> Option<Take> {
        let ClaimFor {
            root,
            trusted,
            dir,
            departing,
        } = claim;
        if self.claimed_root() != root.as_deref() {
            let leaving = !matches!(self.owner, Ownership::Unclaimed);
            let old = std::mem::replace(&mut self.owner, Ownership::Unclaimed);
            // A lock still being taken keeps its claim until the worker
            // answers, to save what the store held under it.
            if let (
                Ownership::Owner {
                    guard,
                    record: Record::Taking { dir, worker, load },
                    ..
                },
                Some(snapshot),
            ) = (old, departing)
            {
                self.departing.push(Departing {
                    guard,
                    dir,
                    worker,
                    load,
                    snapshot,
                });
            }
            if leaving {
                // Its requests' numbers go on, so a reply for the old root
                // is never taken for one for the new. The buffers stay, for
                // the changesets lent them; nothing needs them now.
                let (window, loads, buffers) = (self.window, self.loads, self.buffers.clone());
                let departing = std::mem::take(&mut self.departing);
                *self = Self::new();
                (self.window, self.loads, self.departing, self.buffers) =
                    (window, loads, departing, buffers);
            }
            let root = root?;
            match owners.claim(&root, self.window) {
                Claim::Local(by) => {
                    self.owner = Ownership::Local {
                        root,
                        by,
                        owners: owners.clone(),
                    };
                    self.keep_chat_only();
                    return None;
                }
                Claim::Owner(guard) => {
                    self.owner = Ownership::Owner {
                        guard,
                        trusted,
                        record: Record::Off,
                    };
                }
            }
            return self.take(dir?, worker);
        }
        let Ownership::Owner {
            guard,
            trusted: was,
            record,
        } = &mut self.owner
        else {
            return None;
        };
        *was = trusted;
        match (dir, &record) {
            // Trusted now: the lock, then the record.
            (Some(dir), Record::Off) => self.take(dir, worker),
            // No longer: what was asked for it is refused, the lock goes
            // after it, and nothing more is written for this root: another
            // process may own it before trust comes back.
            (None, Record::Taking { dir, worker, .. })
            | (None, Record::Held { dir, worker })
            | (None, Record::Failed { dir, worker })
            | (None, Record::Unlocked { dir, worker }) => {
                worker.set_trusted(dir, guard.root(), false);
                guard.let_go();
                *record = Record::Forfeited;
                self.worktree_jobs.renew();
                None
            }
            _ => None,
        }
    }

    /// Asks the worker to take the lock in `dir` for the owner's claim,
    /// and to read the record unless it has been taken in.
    fn take(&mut self, dir: PathBuf, worker: &Arc<RecordWorker>) -> Option<Take> {
        self.loads += 1;
        let load = self.loads;
        let read = !self.adopted;
        let Ownership::Owner { guard, record, .. } = &mut self.owner else {
            return None;
        };
        worker.set_trusted(&dir, guard.root(), true);
        let claim = guard.claim();
        let token = worker.token(&dir, claim)?;
        guard.hold(worker, &dir);
        *record = Record::Taking {
            dir,
            worker: worker.clone(),
            load,
        };
        Some(Take {
            token,
            load,
            claim,
            read,
        })
    }

    /// The record that couldn't be read, asked for again.
    pub(crate) fn retry(&mut self) -> Option<Take> {
        let Ownership::Owner {
            record: Record::Failed { dir, worker } | Record::Unlocked { dir, worker },
            ..
        } = &self.owner
        else {
            return None;
        };
        let (dir, worker) = (dir.clone(), worker.clone());
        self.take(dir, &worker)
    }

    /// Load `load` came back as `taken`, each whole-file operation's file
    /// read from `open` (the open buffers' texts) else as the disk had it.
    /// Whether the owner now holds the lock with its record taken in, so
    /// the record is to be written. Another process holding the lock makes
    /// this the window's own store.
    pub(crate) fn taken(
        &mut self,
        load: u64,
        claim: u64,
        taken: Result<Taken, RecordError>,
        open: &HashMap<PathBuf, String>,
    ) -> bool {
        let Ownership::Owner { guard, record, .. } = &mut self.owner else {
            return false;
        };
        if guard.claim() != claim {
            return false;
        }
        let Record::Taking {
            dir,
            worker,
            load: asked,
        } = record
        else {
            return false;
        };
        if *asked != load {
            return false;
        }
        let (dir, worker) = (dir.clone(), worker.clone());
        match taken {
            Ok(Taken::Busy) => {
                let root = guard.root().to_owned();
                let owners = guard.owners().clone();
                // The claim goes, so another window here finds no owner.
                self.owner = Ownership::Local {
                    root,
                    by: OwnedBy::Process,
                    owners,
                };
                self.keep_chat_only();
                false
            }
            Ok(Taken::Held(loaded)) => {
                let read = loaded.is_some();
                if let Some(Loaded {
                    record: Some(mut saved),
                    disk,
                }) = loaded
                {
                    recheck_patches(&mut saved, open, &disk);
                    if !self.adopt_record(saved) {
                        // Kept as it is, never written over.
                        self.set_record(Record::Failed { dir, worker });
                        return false;
                    }
                }
                if read {
                    self.adopted = true;
                }
                self.set_record(Record::Held { dir, worker });
                true
            }
            Err(RecordError::Io(_)) => {
                *record = Record::Failed { dir, worker };
                false
            }
            Err(RecordError::Lock(_)) => {
                *record = Record::Unlocked { dir, worker };
                false
            }
            // Trust changed meanwhile: its claim follows that.
            Err(RecordError::Stale | RecordError::Closed) => {
                *record = Record::Forfeited;
                guard.let_go();
                false
            }
        }
    }

    /// Whether the owner's lock and record are still being asked for.
    pub(crate) fn is_taking(&self) -> bool {
        matches!(
            self.owner,
            Ownership::Owner {
                record: Record::Taking { .. },
                ..
            }
        )
    }

    /// Whether load `load` of claim `claim` is one of a root left.
    pub(crate) fn is_departing(&self, load: u64, claim: u64) -> bool {
        (self.departing.iter()).any(|gone| gone.load == load && gone.guard.claim() == claim)
    }

    /// Load `load` of a root left before it came, as `taken`: the lanes
    /// kept from when it was left are merged, as the live side, into the
    /// record read, and saved under the old claim, which is then given
    /// back. Another process holding the root drops them; a failed read
    /// leaves the record as it is. A store come back to the root meanwhile
    /// is the window's own only because that claim still held it: it's
    /// left unclaimed, to claim the root again, and the record it reads
    /// then has what was saved. Whether it's to claim again.
    pub(crate) fn departed(
        &mut self,
        load: u64,
        claim: u64,
        taken: Result<Taken, RecordError>,
        open: &HashMap<PathBuf, String>,
    ) -> bool {
        let Some(at) = (self.departing.iter())
            .position(|gone| gone.load == load && gone.guard.claim() == claim)
        else {
            return false;
        };
        let Departing {
            mut guard,
            dir,
            worker,
            snapshot,
            ..
        } = self.departing.remove(at);
        let record = match taken {
            Ok(Taken::Held(None)) => Some(snapshot),
            Ok(Taken::Held(Some(Loaded { record, disk }))) => {
                let mut scratch = Self::from_snapshot(snapshot);
                match record {
                    None => Some(scratch.detached_record()),
                    Some(mut saved) => {
                        recheck_patches(&mut saved, open, &disk);
                        scratch
                            .adopt_record(saved)
                            .then(|| scratch.detached_record())
                    }
                }
            }
            _ => None,
        };
        if let (Some(record), Some(token)) = (record, worker.token(&dir, claim)) {
            worker.save(token, record);
        }
        guard.let_go();
        let returned = matches!(
            &self.owner,
            Ownership::Local { root, .. } if root.as_path() == guard.root()
        );
        drop(guard);
        if returned {
            self.owner = Ownership::Unclaimed;
        }
        returned
    }

    /// A store of `snapshot`, its lanes and their work as they stood. It
    /// starts with no lanes, not even lane 1, so none made now is taken for
    /// one of the snapshot's.
    fn from_snapshot(snapshot: LaneRecord) -> Self {
        let mut store = Self::new();
        store.lanes = Lanes::restore(Vec::new(), Some(1), |_| (Hunks::default(), None));
        store.adopt_record(snapshot);
        store
    }

    /// The record of the lanes as this store holds them, their work the
    /// detached files alone (no buffer is at hand).
    fn detached_record(&self) -> LaneRecord {
        let patches = (self.work.iter())
            .map(|(id, work)| {
                let files = work.detached.clone();
                (*id, LanePatch { files })
            })
            .filter(|(_, patch)| !patch.is_empty())
            .collect();
        LaneRecord {
            lanes: self.lanes.iter().cloned().collect(),
            next: self.lanes.next_number(),
            patches,
            accepted: self.accepted(),
            worktrees: self.worktree_record(),
            cleared: self.worktree_jobs.cleared.clone(),
        }
    }

    /// The worktree lanes' worktrees and ledgers, as the record keeps them.
    fn worktree_record(&self) -> BTreeMap<LaneId, (WorktreeRefs, Ledger)> {
        (self.worktrees.iter())
            .map(|(id, worktree)| (*id, (worktree.refs.clone(), worktree.ledger.clone())))
            .collect()
    }

    fn set_record(&mut self, new: Record) {
        if let Ownership::Owner { record, .. } = &mut self.owner {
            *record = new;
        }
    }

    /// A token to write the record under: only an owner's, of a trusted
    /// folder, holding the lock with its record taken in.
    pub(crate) fn record_token(&self) -> Option<RecordToken> {
        match &self.owner {
            Ownership::Owner {
                guard,
                record: Record::Held { dir, worker },
                ..
            } => worker.token(dir, guard.claim()),
            _ => None,
        }
    }

    /// The lanes that have accepted a hunk since their turn last started
    /// with nothing pending.
    fn accepted(&self) -> BTreeSet<LaneId> {
        (self.work.iter())
            .filter(|(_, work)| {
                work.settled || work.files.iter().any(|(_, counts)| counts.accepted > 0)
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Whether this is the window's own store, its root's lanes another's.
    #[allow(dead_code)] // The Agents panel (card 10) reads it.
    pub(crate) fn is_local(&self) -> bool {
        matches!(self.owner, Ownership::Local { .. })
    }

    /// Lane `id` as it is shown: `lane 2`, or in a window's own store
    /// `lane 1 (this window)`, numbered apart from the record's.
    #[allow(dead_code)] // The Agents panel and lane marks (cards 10, 11) show it.
    pub(crate) fn label(&self, id: LaneId) -> String {
        let number = id.get();
        if self.is_local() {
            tr!("workbench-lane-this-window", number = number).to_string()
        } else {
            tr!("workbench-lane-label", number = number).to_string()
        }
    }

    /// Opens a lane in `Working`, as `lane.open` and New agent terminal
    /// do: refused in a window whose root's lanes are another's, for a
    /// worktree in a folder not trusted, for a session another lane of the
    /// agent holds, and once every number is spent.
    pub(crate) fn open_lane(
        &mut self,
        name: Arc<str>,
        agent: Arc<str>,
        session: Option<Arc<str>>,
        kind: LaneKind,
        backing: Backing,
        started: SystemTime,
    ) -> Result<LaneId, Refused> {
        let trusted = match &self.owner {
            Ownership::Local { root, by, owners } => {
                return Err(Refused::NotOwner(owners.owned_by(root, *by)));
            }
            // Not until the lock is held: another process may hold it.
            Ownership::Owner {
                record: Record::Taking { .. } | Record::Unlocked { .. },
                ..
            } => return Err(Refused::Pending),
            Ownership::Owner {
                record: Record::Forfeited,
                trusted: true,
                ..
            } => return Err(Refused::Reopen),
            Ownership::Owner { trusted, .. } => *trusted,
            Ownership::Unclaimed => false,
        };
        if backing == Backing::Worktree && !trusted {
            return Err(Refused::Untrusted);
        }
        if (session.as_deref())
            .is_some_and(|session| self.lanes.lane_for(&agent, session).is_some())
        {
            return Err(Refused::SessionTaken);
        }
        (self.lanes)
            .open(name, agent, session, kind, backing, started)
            .ok_or(Refused::Exhausted)
    }

    /// Holds `proposals`, the current API chat's under the store's root,
    /// in lane 1's work, after any earlier chat's. A new root's lanes start
    /// with none.
    pub(crate) fn follow_chat(&mut self, proposals: &Rc<RefCell<ChatProposals>>) {
        self.chats.retain(|held| !Rc::ptr_eq(held, proposals));
        self.chats.push(proposals.clone());
    }

    /// The current API chat's proposals lane 1 holds.
    #[cfg(test)]
    pub(crate) fn chat_proposals(&self) -> Option<Rc<RefCell<ChatProposals>>> {
        self.chats.last().cloned()
    }

    /// Lane `id`'s work no buffer holds now: restored from the record, or
    /// detached as its file's last editor closed.
    #[cfg_attr(not(test), allow(dead_code))] // The Changes panel (card 12) lists it.
    pub(crate) fn detached(&self, id: LaneId) -> &[PatchFile] {
        self.work.get(&id).map_or(&[], |work| &work.detached)
    }
}

/// The lanes' buffers (`lane_buffers.rs`).
impl LaneStore {
    /// The one buffer of each file the lanes use.
    pub(crate) fn buffers(&self) -> &SharedLaneBuffers {
        &self.buffers
    }

    /// The buffers the lanes' work is on: their kept turns' files, their
    /// proposals made outside a turn, and the API chats' own (not handed
    /// in, or in a review given back).
    pub(crate) fn referenced(&self) -> HashSet<BufferId> {
        let mut referenced = HashSet::new();
        for work in self.work.values() {
            for turn in &work.turns {
                referenced.extend(turn.changeset.buffers());
            }
            let at_hand = work.loose.iter().filter(|loose| loose.detached.is_none());
            referenced.extend(at_hand.map(|loose| loose.buffer));
        }
        referenced.extend(self.chat_proposals_at_hand().map(|(buffer, _)| buffer));
        referenced
    }

    /// The API chats' proposals on a buffer at hand ([`Self::referenced`]),
    /// with their buffers.
    fn chat_proposals_at_hand(
        &self,
    ) -> impl Iterator<Item = (BufferId, Rc<RefCell<ProposedChange>>)> + '_ {
        (self.chats.iter()).flat_map(move |chat| {
            let mut chat = chat.borrow_mut();
            let unhanded = (chat.unhanded().into_iter())
                .filter(|(_, proposal)| !self.chat_detached_holds(proposal))
                .map(|(_, proposal)| {
                    let buffer = proposal.borrow().buffer();
                    (buffer, proposal)
                });
            let returned: Vec<_> = (chat.returned_mut())
                .flat_map(|changeset| {
                    (changeset.proposals())
                        .map(|(_, buffer, proposal)| (buffer, proposal.clone()))
                        .collect::<Vec<_>>()
                })
                .collect();
            unhanded.chain(returned).collect::<Vec<_>>()
        })
    }

    /// The API chats' hunks detached as their file's last editor closed, as
    /// the record keeps them: their undecided hunks, of proposals not
    /// handed in and of reviews given back.
    fn chat_detached_files(&self) -> Vec<PatchFile> {
        let unhanded = (self.chat_detached.iter()).map(|(_, key, detached)| {
            (
                key.clone(),
                PatchChange::from_hunks(detached.base(), detached.hunks()),
            )
        });
        let returned: Vec<(PathBuf, Option<PatchChange>)> = (self.chats.iter())
            .flat_map(|chat| {
                let mut chat = chat.borrow_mut();
                (chat.returned_mut())
                    .flat_map(|changeset| {
                        (changeset.detached())
                            .map(|(path, base, hunks)| {
                                (path.to_owned(), PatchChange::from_hunks(base, hunks))
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        (unhanded.chain(returned))
            .filter_map(|(path, change)| {
                Some(PatchFile {
                    path,
                    change: change?,
                })
            })
            .collect()
    }

    /// Takes the API chats' detached proposals handed in since they were
    /// detached: `shown`, the changeset the panel shows, or a review given
    /// back, takes each it holds ([`Changeset::adopt_detached`]), to make
    /// it again as the file comes back; one none holds is let go.
    pub(crate) fn hand_over_chat_detached(&mut self, mut shown: Option<&mut Changeset>) {
        let unhanded: Vec<Rc<RefCell<ProposedChange>>> = (self.chats.iter())
            .flat_map(|chat| chat.borrow().unhanded())
            .map(|(_, proposal)| proposal)
            .collect();
        let handed: Vec<_> = (self.chat_detached)
            .extract_if(.., |(proposal, ..)| {
                !unhanded.iter().any(|held| Rc::ptr_eq(held, proposal))
            })
            .collect();
        for (proposal, _, detached) in handed {
            if (shown.as_deref_mut())
                .is_some_and(|shown| shown.adopt_detached(&proposal, detached.clone()))
            {
                continue;
            }
            for chat in &self.chats {
                let mut chat = chat.borrow_mut();
                if (chat.returned_mut())
                    .any(|kept| kept.adopt_detached(&proposal, detached.clone()))
                {
                    break;
                }
            }
        }
    }

    /// The new files the lanes propose still pending: kept turns', and the
    /// API chats' own.
    pub(crate) fn pending_new_files(&self) -> Vec<PathBuf> {
        let turns = (self.work.values())
            .flat_map(|work| &work.turns)
            .flat_map(|turn| turn.changeset.pending_new_files().map(Path::to_owned));
        let chats = (self.chats.iter()).flat_map(|chat| chat.borrow_mut().pending_new_files());
        turns.chain(chats).collect()
    }

    /// Whether `proposal` is an API chat's not handed in yet.
    fn chat_unhanded(&self, proposal: &Rc<RefCell<ProposedChange>>) -> bool {
        (self.chats.iter()).any(|chat| {
            (chat.borrow().unhanded().iter()).any(|(_, held)| Rc::ptr_eq(held, proposal))
        })
    }

    /// Whether `proposal`, the API chat's, is detached ([`LaneStore::chat_detached`]).
    fn chat_detached_holds(&self, proposal: &Rc<RefCell<ProposedChange>>) -> bool {
        (self.chat_detached.iter()).any(|(held, ..)| Rc::ptr_eq(held, proposal))
    }

    /// Every lane's proposals on `buffer`: made outside a turn, in the
    /// turns the panel doesn't show (the shown one's are the panel's), and
    /// in the API chats' reviews given back.
    pub(crate) fn proposals_on(&self, buffer: BufferId) -> Vec<Rc<RefCell<ProposedChange>>> {
        let loose = (self.work.values())
            .flat_map(|work| &work.loose)
            .filter(|loose| loose.buffer == buffer && loose.detached.is_none())
            .map(|loose| loose.proposal.clone());
        let turns = (self.work.values())
            .flat_map(|work| &work.turns)
            .flat_map(|turn| turn.changeset.proposals())
            .filter(|(_, on, _)| *on == buffer)
            .map(|(_, _, proposal)| proposal.clone());
        // Not the chat's proposals not handed in yet: until a changeset
        // takes one, which keeps the checkpoint of its accepts, nothing
        // decides it (`agent_tools.rs`).
        let chats = (self.chat_proposals_at_hand())
            .filter(|(on, proposal)| *on == buffer && !self.chat_unhanded(proposal))
            .map(|(_, proposal)| proposal);
        loose.chain(turns).chain(chats).collect()
    }

    /// Lane `id`'s proposals made outside a turn on a buffer at hand, with
    /// their buffers.
    pub(crate) fn loose_of(&self, id: LaneId) -> Vec<(BufferId, Rc<RefCell<ProposedChange>>)> {
        (self.work.get(&id).into_iter())
            .flat_map(|work| &work.loose)
            .filter(|loose| loose.detached.is_none())
            .map(|loose| (loose.buffer, loose.proposal.clone()))
            .collect()
    }

    /// Each lane's detached hunks, by the file they're of: restored from
    /// the record, and detached as their file's last editor closed, made
    /// outside a turn, in a turn the panel doesn't show, or by an API chat.
    fn detached_hunks(&self) -> Vec<PathBuf> {
        let saved = (self.work.values())
            .flat_map(|work| &work.detached)
            .filter(|file| matches!(file.change, PatchChange::Hunks { .. }))
            .map(|file| file.path.clone());
        let closed = (self.work.values())
            .flat_map(|work| &work.loose)
            .filter(|loose| loose.detached.is_some())
            .filter_map(|loose| loose.path.clone());
        let turns = (self.work.values())
            .flat_map(|work| &work.turns)
            .flat_map(|turn| turn.changeset.detached())
            .map(|(path, ..)| path.to_owned());
        let chats = (self.chat_detached.iter()).map(|(_, key, _)| key.clone());
        let returned = (self.chats.iter()).flat_map(|chat| {
            let mut chat = chat.borrow_mut();
            (chat.returned_mut())
                .flat_map(|changeset| {
                    (changeset.detached())
                        .map(|(path, ..)| path.to_owned())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        });
        (saved
            .chain(closed)
            .chain(turns)
            .chain(chats)
            .chain(returned))
        .collect()
    }

    /// The keys ([`crate::lane_buffers::key`]) of the files any lane has
    /// detached hunks of, which a buffer of the file takes back.
    pub(crate) fn detached_keys(&self) -> HashSet<PathBuf> {
        (self.detached_hunks().iter())
            .map(|path| crate::lane_buffers::key(path))
            .collect()
    }

    /// Whether any lane has detached hunks.
    pub(crate) fn has_detached_hunks(&self) -> bool {
        !self.detached_hunks().is_empty()
    }

    /// The file `buffer` is now, `path` (whose key is `key`), its editor
    /// having renamed it or saved it as another: the proposals on it, made
    /// outside a turn or in a kept turn, are that file's from now on.
    pub(crate) fn rename_buffer(&mut self, buffer: BufferId, key: &Path, path: &Path) {
        for work in self.work.values_mut() {
            let on = (work.loose.iter_mut())
                .filter(|loose| loose.buffer == buffer && loose.detached.is_none());
            for loose in on {
                loose.path = Some(key.to_owned());
            }
            for turn in &mut work.turns {
                turn.changeset.rename_buffer(buffer, path);
            }
        }
        for chat in &self.chats {
            chat.borrow_mut().rename_buffer(buffer, key, path);
        }
    }

    /// Detaches every lane's undecided hunks on `buffer`, the file `key`'s,
    /// whose last editor closed, `snapshot` (the buffer's text as it went)
    /// as their base: those made outside a turn kept with their proposal,
    /// those of a turn the panel doesn't show with the turn. A proposal
    /// with none undecided leaves as it is counted.
    pub(crate) fn detach_buffer(
        &mut self,
        buffer: BufferId,
        key: &Path,
        snapshot: &BufferSnapshot,
    ) {
        for work in self.work.values_mut() {
            let on = (work.loose.iter_mut())
                .filter(|loose| loose.buffer == buffer && loose.detached.is_none());
            for loose in on {
                loose.detached = DetachedHunks::of(&loose.proposal.borrow(), snapshot)
                    .filter(DetachedHunks::undecided);
                loose.path = Some(key.to_owned());
            }
            for turn in &mut work.turns {
                turn.changeset.detach(buffer, snapshot);
            }
        }
        for chat in &self.chats {
            let mut chat = chat.borrow_mut();
            for (_, proposal) in chat.unhanded() {
                if proposal.borrow().buffer() != buffer {
                    continue;
                }
                let detached = DetachedHunks::of(&proposal.borrow(), snapshot)
                    .filter(DetachedHunks::undecided);
                if let Some(detached) = detached {
                    (self.chat_detached).retain(|(held, ..)| !Rc::ptr_eq(held, &proposal));
                    (self.chat_detached).push((proposal, key.to_owned(), detached));
                }
            }
            for changeset in chat.returned_mut() {
                changeset.detach(buffer, snapshot);
            }
        }
    }

    /// Makes every kept turn's files detached of the file `key` again on
    /// `buffer` ([`restore_turn`], through `editors` and the lanes'
    /// buffers), and the API chats' reviews given back's. Before
    /// [`LaneStore::restore_detached`], as the turn the panel shows is.
    pub(crate) fn restore_detached_turns(
        &mut self,
        key: &Path,
        buffer: BufferId,
        editors: &[Entity<EditorView>],
        cx: &mut App,
    ) {
        for work in self.work.values_mut() {
            for turn in &mut work.turns {
                restore_turn(turn, key, buffer, editors, cx);
            }
        }
        let mut made = Made::lending(self.buffers.clone());
        for chat in &self.chats {
            let mut chat = chat.borrow_mut();
            for changeset in chat.returned_mut() {
                let paths: Vec<PathBuf> = (changeset.detached())
                    .filter(|(path, ..)| same_file(path, key, key))
                    .map(|(path, ..)| path.to_owned())
                    .collect();
                if paths.is_empty() {
                    continue;
                }
                with_editors(editors, &mut made, cx, |set| {
                    for path in &paths {
                        follow_turn_file(changeset, set, path, buffer).ok();
                    }
                });
            }
        }
    }

    /// Restores every lane's detached hunks of the file `key` made outside
    /// a turn onto `buffer`, as `snapshot` has it now, by the placement
    /// rule ([`PatchChange::restore`]), hunks that can't be placed stale:
    /// a proposal detached as its editor closed is made again in place, so
    /// whoever holds it follows; one restored from the record becomes a
    /// proposal made outside a turn. The turns' come back first
    /// ([`LaneStore::restore_detached_turns`]).
    pub(crate) fn restore_detached(
        &mut self,
        key: &Path,
        buffer: BufferId,
        snapshot: &BufferSnapshot,
    ) {
        // The API chats' not handed in, as a lane's made outside a turn;
        // one the chat has let go of since stays let go.
        let chats = &self.chats;
        let live = |proposal: &Rc<RefCell<ProposedChange>>| {
            (chats.iter()).any(|chat| {
                (chat.borrow().unhanded().iter()).any(|(_, held)| Rc::ptr_eq(held, proposal))
            })
        };
        let chat_files: Vec<_> = (self.chat_detached)
            .extract_if(.., |(proposal, path, _)| {
                !live(proposal) || same_file(path, key, key)
            })
            .collect();
        for (proposal, path, detached) in chat_files {
            if same_file(&path, key, key) && live(&proposal) {
                let origin = proposal.borrow().origin().clone();
                *proposal.borrow_mut() = detached.restore(snapshot, origin);
            }
        }
        for (id, work) in &mut self.work {
            for loose in &mut work.loose {
                let of_file = (loose.path.as_deref()).is_some_and(|path| same_file(path, key, key));
                let Some(detached) = loose.detached.take_if(|_| of_file) else {
                    continue;
                };
                // Its accepts too, so what it wrote stays its lane's.
                let origin = loose.proposal.borrow().origin().clone();
                *loose.proposal.borrow_mut() = detached.restore(snapshot, origin);
                loose.buffer = buffer;
            }
            let Some(lane) = self.lanes.get(*id) else {
                continue;
            };
            let origin = Origin::Ai {
                agent: lane.agent.clone(),
                session: lane.sessions.first().cloned().unwrap_or_default(),
            };
            let files: Vec<PatchFile> = (work.detached)
                .extract_if(.., |file| {
                    matches!(file.change, PatchChange::Hunks { .. })
                        && same_file(&file.path, key, key)
                })
                .collect();
            for file in files {
                let Some(proposal) = file.change.restore(snapshot, origin.clone()) else {
                    continue;
                };
                work.loose.push(Loose {
                    buffer,
                    path: Some(key.to_owned()),
                    proposal: Rc::new(RefCell::new(proposal)),
                    detached: None,
                    saved: None,
                });
            }
        }
    }
}

/// Whether `saved`, a detached file's path, is the file at `path`, whose key
/// is `key`: the same path, or the same key, by whatever name (a symlink's
/// may differ from its target's).
fn same_file(saved: &Path, path: &Path, key: &Path) -> bool {
    saved == path || saved == key || crate::lane_buffers::key(saved) == key
}

/// Makes each of `turn`'s files detached of the file `key` again on
/// `buffer` ([`follow_turn_file`]), through `editors` and the lanes'
/// buffers.
pub(crate) fn restore_turn(
    turn: &mut AiChanges,
    key: &Path,
    buffer: BufferId,
    editors: &[Entity<EditorView>],
    cx: &mut App,
) {
    let paths: Vec<PathBuf> = (turn.changeset.detached())
        .filter(|(path, ..)| same_file(path, key, key))
        .map(|(path, ..)| path.to_owned())
        .collect();
    if paths.is_empty() {
        return;
    }
    let changeset = &mut turn.changeset;
    with_editors(editors, &mut turn.made, cx, |set| {
        for path in &paths {
            follow_turn_file(changeset, set, path, buffer).ok();
        }
    });
}

/// Follows `path` of `changeset` to `buffer`, a new buffer of the file
/// whose previous one is gone: if its hunks were detached as the old
/// buffer's last editor closed, they are made again as detached, placed on
/// the buffer's text by the placement rule, so hunks over edits discarded
/// come back stale ([`Changeset::reattach`]); else [`Changeset::rebind`]
/// follows them if they stand where they stood.
///
/// # Errors
/// [`Changeset::reattach`]'s or [`Changeset::rebind`]'s.
pub(crate) fn follow_turn_file(
    changeset: &mut Changeset,
    set: &mut impl BufferSet,
    path: &Path,
    buffer: BufferId,
) -> Result<(), ChangesetError> {
    if changeset.detached().any(|(known, ..)| known == path) {
        changeset.reattach(set, path, buffer)
    } else {
        changeset.rebind(set, path, buffer)
    }
}

impl LaneStore {
    /// Shows `changeset`, a turn of lane `id`'s, in the AI Changes panel in
    /// place of the turn shown before, which stays in its lane's work while
    /// it has hunks to decide. Only lane 1's turns show there at once;
    /// another lane's is kept in its work until Review brings it.
    pub(crate) fn set_changeset(
        workbench: &mut Workbench,
        id: LaneId,
        changeset: Changeset,
        returned: Option<Returned>,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        Self::set_changeset_for(workbench, id, changeset, returned, None, window, cx)
    }

    /// [`LaneStore::set_changeset`] for the turn of API chat `owner`, which
    /// is the chat its feedback is sent to: carried from the turn's start,
    /// never read from the chat showing now.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_changeset_for(
        workbench: &mut Workbench,
        id: LaneId,
        changeset: Changeset,
        returned: Option<Returned>,
        owner: Option<fe_chat::ChatId>,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        let mut turn = workbench.lanes.read(cx).lane_turn(id, changeset);
        turn.returned = returned;
        // Another lane's turn belongs to the chat that owns the lane
        // (checked when its feedback is sent).
        turn.chat = owner;
        if id != chat_lane() {
            workbench
                .lanes
                .update(cx, |store, _| store.keep_turn(id, turn));
            return workbench.sync_lanes(cx);
        }
        workbench.show_turn(turn, window, cx);
    }

    /// `changeset` as a turn of lane `id`'s, lending the lanes' buffers.
    fn lane_turn(&self, id: LaneId, changeset: Changeset) -> AiChanges {
        let mut turn = AiChanges::new(changeset);
        turn.lane = Some(id);
        turn.made.lanes = Some(self.buffers.clone());
        turn
    }

    /// Keeps `changeset`, a turn of lane `id`'s (not the chat's), in its
    /// work, as [`LaneStore::set_changeset`] does, where no window is at
    /// hand.
    pub(crate) fn keep_changeset(&mut self, id: LaneId, changeset: Changeset) {
        let turn = self.lane_turn(id, changeset);
        self.keep_turn(id, turn);
    }
}

/// Worktree lanes (`lane_worktree.rs`).
impl LaneStore {
    /// The folder the record is kept in, while it is held: where the
    /// owner's worktrees go.
    pub(crate) fn record_dir(&self) -> Option<&Path> {
        match &self.owner {
            Ownership::Owner {
                record: Record::Held { dir, .. },
                trusted: true,
                ..
            } => Some(dir),
            _ => None,
        }
    }

    pub(crate) fn worktree(&self, id: LaneId) -> Option<&LaneWorktree> {
        self.worktrees.get(&id)
    }

    pub(crate) fn worktrees(&self) -> impl Iterator<Item = &LaneWorktree> {
        self.worktrees.values()
    }

    /// The ids of lane `id`'s kept turns, oldest first.
    pub(crate) fn turn_ids(&self, id: LaneId) -> Vec<String> {
        (self.work.get(&id).into_iter().flat_map(|work| &work.turns))
            .map(|turn| turn.changeset.turn_id().to_owned())
            .collect()
    }

    /// The origins of lane `id`'s kept turns, oldest first.
    #[cfg(test)]
    pub(crate) fn turn_origins(&self, id: LaneId) -> Vec<Origin> {
        (self.work.get(&id).into_iter().flat_map(|work| &work.turns))
            .map(|turn| turn.changeset.origin().clone())
            .collect()
    }

    /// Holds `worktree` as its lane's, if the lane is here.
    pub(crate) fn set_worktree(&mut self, worktree: LaneWorktree) {
        if self.lanes.get(worktree.lane).is_some() {
            self.worktrees.insert(worktree.lane, worktree);
        }
    }

    /// Worktree lane `id` frozen at `tree`, its newest revision: a running
    /// turn ends, a decided lane with new hunks goes back to review
    /// ([`Lane::freeze`]), its hunks as last counted.
    pub(crate) fn freeze(&mut self, id: LaneId, tree: TreeId) -> Option<LaneState> {
        let work = self.work.get(&id);
        let hunks = Hunks {
            pending: self.lanes.get(id)?.pending,
            any_accepted: work.is_some_and(|work| {
                work.settled || work.files.iter().any(|(_, counts)| counts.accepted > 0)
            }),
        };
        self.lanes.get_mut(id)?.freeze(tree, hunks)
    }

    /// The live tree of worktree lane `id`'s worktree is `live`: if it no
    /// longer equals its newest revision's, the agent wrote again and its
    /// next turn starts ([`Lane::observe_tree`]).
    pub(crate) fn observe_tree(&mut self, id: LaneId, live: &TreeId) -> Option<LaneState> {
        let started = self.lanes.get_mut(id)?.observe_tree(live)?;
        let work = self.work.entry(id).or_default();
        if work
            .files
            .iter()
            .all(|(_, counts)| counts.pending + counts.stale == 0)
        {
            work.settled = false;
        }
        Some(started)
    }
}

impl Workbench {
    /// Puts `turn` on the AI Changes panel and shows it, in place of the
    /// turn there, which stays in its lane's work.
    fn show_turn(&mut self, turn: AiChanges, window: &mut Window, cx: &mut Context<Self>) {
        // The turn it replaces leaves no review tabs behind.
        self.discard_ai_reviews(window, cx);
        self.keep_shown_turn(cx);
        self.ai_changes = Some(turn);
        self.ai_changes_panel(cx);
        self.sync_ai_changes(cx);
        self.run_dock_op(DockOp::ShowAiChanges, window, cx);
    }

    /// Moves the turn the AI Changes panel shows, if it's a lane's, into its
    /// lane's work, for something else to take the panel.
    pub(crate) fn keep_shown_turn(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.ai_changes.as_ref().and_then(|state| state.lane) else {
            return;
        };
        let Some(mut turn) = self.ai_changes.take() else {
            return;
        };
        // A turn its chat asked back (the API chat's, whose proposals keep
        // its decisions) goes back now, as the panel lets go of it, and
        // isn't kept in the lane's work.
        if turn.returned.is_some() {
            return;
        }
        turn.set_aside();
        self.lanes.update(cx, |store, _| store.keep_turn(id, turn));
    }

    /// Forgets lane turn `turn_id`, which a Review of it again replaces:
    /// its kept copy goes, and its accepted hunks, kept or shown, are
    /// settled first, so what it wrote stays its lane's. The shown turn
    /// is the caller's to take off the panel.
    pub(crate) fn drop_lane_turn(&mut self, turn_id: &str, cx: &mut Context<Self>) {
        let editors = self.file_editors(cx);
        let shown = (self.ai_changes.as_mut())
            .filter(|state| state.changeset.turn_id() == turn_id)
            .and_then(|state| {
                let id = state.lane?;
                let entries = with_editors(&editors, &mut state.made, cx, |set| {
                    state.changeset.files(set)
                });
                Some((id, entries))
            });
        self.lanes.update(cx, |store, cx| {
            let mut dropped: Vec<(LaneId, Vec<FileEntry>)> = shown.into_iter().collect();
            for (id, work) in &mut store.work {
                work.turns.retain_mut(|turn| {
                    if turn.changeset.turn_id() != turn_id {
                        return true;
                    }
                    let entries = with_editors(&editors, &mut turn.made, cx, |set| {
                        turn.changeset.files(set)
                    });
                    dropped.push((*id, entries));
                    false
                });
            }
            for (id, entries) in dropped {
                let mut tally = Tally::default();
                for entry in &entries {
                    tally.settle(Some(&entry.path), entry.counts);
                }
                store.settle(id, tally);
            }
        });
    }

    /// Registers `proposal`, an Apply's on `buffer`, with the lane its
    /// origin belongs to, if any, and counts that lane again.
    pub(crate) fn adopt_proposal(
        &mut self,
        buffer: BufferId,
        path: Option<PathBuf>,
        proposal: Rc<RefCell<ProposedChange>>,
        cx: &mut Context<Self>,
    ) {
        let origin = proposal.borrow().origin().clone();
        let Some(id) = self.lanes.read(cx).lane_of(&origin) else {
            return;
        };
        self.lanes
            .update(cx, |store, _| store.adopt(id, buffer, path, proposal));
        self.sync_lanes(cx);
    }

    /// Rejects every undecided hunk of lane `id`'s work, kept turns, the
    /// shown one and loose proposals, as clearing an Abandoned lane does once the user
    /// says so; no text is touched. A hunk whose buffer an editor holds is
    /// rejected through it, so its counts follow; one whose buffer none
    /// holds any more is rejected as recorded
    /// ([`ProposedChange::reject_undecided`]). The open editors redraw and
    /// the lane is counted again. Returns how many hunks are still
    /// undecided after it: none, unless a rejection failed.
    pub(crate) fn reject_lane_work(&mut self, id: LaneId, cx: &mut Context<Self>) -> usize {
        let editors = self.file_editors(cx);
        let remaining = self.lanes.update(cx, |store, cx| {
            let Some(work) = store.work.get_mut(&id) else {
                return 0;
            };
            let mut remaining = 0;
            for turn in &mut work.turns {
                remaining += reject_turn(turn, &editors, cx);
            }
            for loose in &mut work.loose {
                let mut proposal = loose.proposal.borrow_mut();
                proposal.reject_undecided();
                remaining += undecided(&proposal);
                loose.detached = None;
            }
            remaining
        });
        let shown = (self.ai_changes.as_mut()).filter(|state| state.lane == Some(id));
        let remaining = remaining + shown.map_or(0, |turn| reject_turn(turn, &editors, cx));
        for editor in &editors {
            editor.update(cx, |_, cx| cx.notify());
        }
        self.sync_lanes(cx);
        remaining
    }

    /// Shows lane `id`'s undecided work for review: the AI Changes panel,
    /// if it shows the lane's turn with hunks it can show; else the first of
    /// its other work that can be, in the order of the turn shown, the kept
    /// turns' files, then the loose proposals (Apply's):
    ///
    /// - hunks in a file go to its editor, brought forward and focused, the
    ///   caret on the first undecided one. A file whose tab was closed is
    ///   opened again and its hunks followed there; a turn's as
    ///   [`follow_turn_file`] follows them, a loose proposal's placed as a
    ///   saved hunk is, stale where they can't be (its hunks detached as
    ///   the file closed, if they were). An untitled
    ///   buffer's come back in a new one holding its text.
    /// - a kept turn's new file takes the turn back to the panel and is
    ///   reviewed there.
    ///
    /// Work that can't be shown (its file gone or changed, or a new file
    /// while a refactor preview has the panel, which stays) is passed over;
    /// with none that can, a toast says so. Whether it showed any, or is
    /// opening a file to.
    ///
    /// A worktree lane's first turn with hunks undecided takes the panel
    /// instead, which shows its new and deleted files too and puts its
    /// hunks on the open editors; only a refactor preview there leaves the
    /// work reviewed as above.
    pub(crate) fn review_lane(
        &mut self,
        id: LaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A file an earlier Review is still opening lands without it.
        self.lanes.update(cx, |store, _| store.opening = None);
        if self.review_worktree_turn(id, window, cx) {
            return true;
        }
        for target in self.review_targets(id, cx) {
            if matches!(&target, Target::File { turn, .. } if self.shows_turn(id, turn))
                && matches!(
                    self.reach(id, &target, cx),
                    Reach::Editor(..) | Reach::NewFile
                )
            {
                self.sync_ai_changes(cx);
                self.run_dock_op(DockOp::ShowAiChanges, window, cx);
                return true;
            }
        }
        self.review_next(id, Vec::new(), window, cx)
    }

    /// [`Workbench::review_lane`] past the turn shown's open files, with
    /// the files in `opened` opened for it already.
    fn review_next(
        &mut self,
        id: LaneId,
        opened: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for target in self.review_targets(id, cx) {
            match self.reach(id, &target, cx) {
                Reach::Editor(editor, proposal) => match &target {
                    Target::File { turn, .. } if self.shows_turn(id, turn) => {
                        self.run_dock_op(DockOp::ShowAiChanges, window, cx);
                    }
                    _ => self.show_proposal(editor, &proposal, window, cx),
                },
                Reach::NewFile => {
                    let Target::File { turn, path } = target else {
                        continue;
                    };
                    if let Some(kept) = self.take_turn(id, &turn, cx) {
                        self.show_turn(kept, window, cx);
                    }
                    self.open_ai_file(path, window, cx);
                }
                Reach::Closed(path) if !opened.contains(&path) => {
                    self.open_to_review(id, path, opened, window, cx);
                    return true;
                }
                Reach::Closed(_) | Reach::No => continue,
            }
            self.sync_ai_changes(cx);
            return true;
        }
        let message = tr!("workbench-dock-agents-review-unavailable").to_string();
        toast::show(cx, Toast::info(message));
        false
    }

    /// Puts worktree lane `id`'s first turn with hunks undecided on the AI
    /// Changes panel and shows it, unless a refactor preview has the panel.
    /// Whether it did.
    fn review_worktree_turn(
        &mut self,
        id: LaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let previewing = (self.ai_changes.as_ref()).is_some_and(|state| state.lane.is_none());
        if previewing || self.lanes.read(cx).worktree(id).is_none() {
            return false;
        }
        let first = (self.review_targets(id, cx).into_iter()).find_map(|target| match target {
            Target::File { turn, .. } => Some(turn),
            Target::Loose(_) => None,
        });
        let Some(turn) = first else {
            return false;
        };
        if let Some(kept) = self.take_turn(id, &turn, cx) {
            self.show_turn(kept, window, cx);
        } else {
            self.sync_ai_changes(cx);
            self.run_dock_op(DockOp::ShowAiChanges, window, cx);
        }
        true
    }

    /// Takes lane `id`'s kept turn `turn` out of its work, for the panel.
    fn take_turn(&mut self, id: LaneId, turn: &str, cx: &mut Context<Self>) -> Option<AiChanges> {
        self.lanes.update(cx, |store, _| {
            let turns = &mut store.work.get_mut(&id)?.turns;
            let at = (turns.iter()).position(|t| t.changeset.turn_id() == turn)?;
            Some(turns.remove(at))
        })
    }

    /// Whether the AI Changes panel shows lane `id`'s turn `turn`.
    fn shows_turn(&self, id: LaneId, turn: &str) -> bool {
        (self.ai_changes.as_ref())
            .is_some_and(|state| state.lane == Some(id) && state.changeset.turn_id() == turn)
    }

    /// Lane `id`'s files and loose proposals with hunks undecided, in the
    /// order Review tries them.
    fn review_targets(&mut self, id: LaneId, cx: &mut Context<Self>) -> Vec<Target> {
        let editors = self.file_editors(cx);
        let targets = |turn: &mut AiChanges, cx: &mut gpui::App| {
            let entries = with_editors(&editors, &mut turn.made, cx, |set| {
                turn.changeset.files(set)
            });
            let id = turn.changeset.turn_id().to_owned();
            (entries.into_iter())
                .filter(|entry| entry.counts.pending + entry.counts.stale > 0)
                .map(move |entry| Target::File {
                    turn: id.clone(),
                    path: entry.path,
                })
        };
        // A refactor preview on the panel is no lane's turn.
        let mut found: Vec<Target> = Vec::new();
        if let Some(state) = (self.ai_changes.as_mut()).filter(|state| state.lane == Some(id)) {
            found.extend(targets(state, cx));
        }
        self.lanes.update(cx, |store, cx| {
            let Some(work) = store.work.get_mut(&id) else {
                return;
            };
            for turn in &mut work.turns {
                found.extend(targets(turn, cx));
            }
            let loose = (work.loose.iter())
                .filter(|loose| undecided(&loose.proposal.borrow()) > 0)
                .map(|loose| Target::Loose(loose.proposal.clone()));
            found.extend(loose);
        });
        found
    }

    /// How `target`, of lane `id`'s, can be shown now. A file open in a
    /// buffer other than the one its hunks are on, which no editor holds
    /// any more, has them followed to it first if they can be, as does an
    /// untitled buffer's proposal, to a new buffer.
    fn reach(&mut self, id: LaneId, target: &Target, cx: &mut Context<Self>) -> Reach {
        let editors = self.open_editors(cx);
        match target {
            Target::File { turn, path } => {
                if self.shows_turn(id, turn) {
                    let Some(state) = self.ai_changes.as_mut() else {
                        return Reach::No;
                    };
                    return reach_file(state, path, &editors, cx);
                }
                // A refactor preview keeps the panel, so no new file shows.
                let previewing = (self.ai_changes.as_ref()).is_some_and(|s| s.lane.is_none());
                let reach = self.lanes.update(cx, |store, cx| {
                    let turns = &mut store.work.get_mut(&id)?.turns;
                    let kept = turns.iter_mut().find(|t| t.changeset.turn_id() == turn)?;
                    Some(reach_file(kept, path, &editors, cx))
                });
                match reach {
                    Some(Reach::NewFile) if previewing => Reach::No,
                    reach => reach.unwrap_or(Reach::No),
                }
            }
            Target::Loose(proposal) => self.reach_loose(id, proposal, &editors, cx),
        }
    }

    /// [`Workbench::reach`] for the loose proposal `proposal`.
    fn reach_loose(
        &mut self,
        id: LaneId,
        proposal: &Rc<RefCell<ProposedChange>>,
        editors: &[Entity<EditorView>],
        cx: &mut Context<Self>,
    ) -> Reach {
        let held = self.lanes.read(cx).work.get(&id).and_then(|work| {
            let loose = (work.loose.iter()).find(|l| Rc::ptr_eq(&l.proposal, proposal))?;
            let saved = (loose.saved.as_ref())
                .and_then(|(snapshot, saved)| PatchChange::detach(saved, snapshot));
            Some((
                loose.buffer,
                loose.path.clone(),
                loose.detached.clone(),
                saved,
            ))
        });
        let Some((buffer, path, detached, saved)) = held else {
            return Reach::No;
        };
        if let Some(editor) = editor_holding(editors, buffer, cx) {
            return Reach::Editor(editor, proposal.clone());
        }
        // Its hunks came off as its file's last editor closed: made again,
        // decisions and all, on the file's buffer once it's open.
        if let Some(detached) = detached {
            let Some(path) = path else {
                return Reach::No;
            };
            let Some(editor) = editor_on(editors, &path, cx) else {
                return match path.is_file() {
                    true => Reach::Closed(path),
                    false => Reach::No,
                };
            };
            let current = editor.read(cx).model().buffer().snapshot();
            let origin = proposal.borrow().origin().clone();
            let fresh = detached.restore(&current, origin);
            self.lanes.update(cx, |store, cx| {
                let loose = (store.work.get_mut(&id).into_iter())
                    .flat_map(|work| &mut work.loose)
                    .find(|l| Rc::ptr_eq(&l.proposal, proposal));
                if let Some(loose) = loose {
                    *proposal.borrow_mut() = fresh;
                    loose.buffer = current.id();
                    loose.detached = None;
                    loose.saved = Some((current, proposal.borrow().clone()));
                    cx.notify();
                }
            });
            return Reach::Editor(editor, proposal.clone());
        }
        let Some(saved) = saved else {
            return Reach::No;
        };
        let editor = match path {
            Some(path) => match editor_on(editors, &path, cx) {
                Some(editor) => editor,
                None if path.is_file() => return Reach::Closed(path),
                None => return Reach::No,
            },
            None => {
                let PatchChange::Hunks { base, .. } = &saved else {
                    return Reach::No;
                };
                let mut made = Made::default();
                with_editors(&[], &mut made, cx, |set| set.create(Path::new(""), base));
                let Some((_, buffer)) = made.buffers.pop() else {
                    return Reach::No;
                };
                let id = buffer.id();
                self.pane().clone().update(cx, |pane, cx| {
                    pane.add(EditorModel::new(buffer, None), cx);
                });
                let editors = self.open_editors(cx);
                let Some(editor) = editor_holding(&editors, id, cx) else {
                    return Reach::No;
                };
                editor
            }
        };
        let current = editor.read(cx).model().buffer().snapshot();
        let origin = proposal.borrow().origin().clone();
        let Some(fresh) = saved.restore(&current, origin) else {
            return Reach::No;
        };
        self.lanes.update(cx, |store, cx| {
            let Some(work) = store.work.get_mut(&id) else {
                return;
            };
            let Some(loose) = (work.loose.iter_mut()).find(|l| Rc::ptr_eq(&l.proposal, proposal))
            else {
                return;
            };
            // What it accepted stays with the buffer that went.
            let mut tally = Tally::default();
            tally.settle(
                loose.path.as_ref(),
                proposal_counts(&proposal.borrow(), None),
            );
            // In place, for whoever else holds the proposal.
            *proposal.borrow_mut() = fresh;
            loose.buffer = current.id();
            loose.saved = Some((current, proposal.borrow().clone()));
            store.settle(id, tally);
            cx.notify();
        });
        Reach::Editor(editor, proposal.clone())
    }

    /// Opens `path` in the active pane, as text, and goes on with the
    /// Review once it is read, or isn't going to be; not if the user has
    /// opened something else meanwhile.
    fn open_to_review(
        &mut self,
        id: LaneId,
        path: PathBuf,
        mut opened: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        opened.push(path.clone());
        let pane = self.pane().clone();
        let svg = crate::loader::is_svg(&path);
        pane.update(cx, |pane, cx| match svg {
            true => pane.open_as_text(path.clone(), window, cx),
            false => pane.open(path.clone(), window, cx),
        });
        let reading = move |pane: &crate::Pane| match svg {
            true => pane.is_reading_text(&path),
            false => pane.is_opening(&path),
        };
        if !reading(pane.read(cx)) {
            self.review_next(id, opened, window, cx);
            return;
        }
        let asked = |pane: &crate::Pane| (pane.open_serial(), pane.navigations());
        let (serial, navigations) = asked(pane.read(cx));
        let wait = cx.observe_in(&pane, window, move |workbench, pane, window, cx| {
            let pane = pane.read(cx);
            let (now, moved) = asked(pane);
            // A tab shown since, by the user, ends the wait as an open
            // does: switching tabs mid-read clears the open, not its serial
            // (and an SVG's read for text isn't an open at all).
            let current = now == serial && moved == navigations;
            if current && reading(pane) {
                return;
            }
            workbench.lanes.update(cx, |store, _| store.opening = None);
            if current {
                workbench.review_next(id, opened.clone(), window, cx);
            }
        });
        self.lanes.update(cx, |store, _| store.opening = Some(wait));
    }

    /// Brings `editor` forward and focuses it, showing `proposal`, the
    /// caret on its first undecided hunk.
    fn show_proposal(
        &mut self,
        editor: Entity<EditorView>,
        proposal: &Rc<RefCell<ProposedChange>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = (self.pane_group(cx).panes().into_iter()).find_map(|pane| {
            let at = (pane.read(cx).tabs().iter()).position(|tab| tab.editor() == Some(&editor))?;
            Some((pane.clone(), at))
        });
        let Some((pane, at)) = shown else {
            return;
        };
        self.activate(pane.clone(), window, cx);
        pane.update(cx, |pane, cx| pane.activate(at, window, cx));
        editor.update(cx, |editor, cx| {
            let mut proposals = editor.proposals().to_vec();
            if !proposals.iter().any(|held| Rc::ptr_eq(held, proposal)) {
                proposals.push(proposal.clone());
                editor.set_proposals(proposals, cx);
            }
            let hunks = proposal.borrow().hunks(editor.model().buffer().current());
            let first = (hunks.iter())
                .filter(|hunk| matches!(hunk.status, HunkStatus::Pending | HunkStatus::Stale))
                .map(|hunk| hunk.range.start)
                .min();
            if let Some(at) = first {
                editor.select_and_reveal(at..at, cx);
            }
        });
        window.focus(&editor.focus_handle(cx), cx);
    }

    /// Lane `id`'s turn starts or ends (`event`): the chat's send, its
    /// reply finishing, failing or being stopped.
    pub(crate) fn lane_turn(&mut self, id: LaneId, event: LaneEvent, cx: &mut Context<Self>) {
        let editors = self.file_editors(cx);
        self.follow_lane_editors(&editors, cx);
        let tally = self.tally(id, &editors, cx);
        let fresh = id == chat_lane() && event == LaneEvent::TurnStarted && tally.pending == 0;
        self.update_lane(id, cx, |store, cx| {
            store.turn(id, event, tally);
            cx.notify();
        });
        // What the API chats accepted before doesn't come back to choose
        // this turn's Accepted or Rejected once its review is given back.
        if fresh {
            let chats = self.lanes.read(cx).chats.clone();
            let mut shown = (self.ai_changes.as_mut())
                .filter(|state| state.lane == Some(chat_lane()))
                .map(|state| &mut state.changeset);
            for chat in &chats {
                chat.borrow_mut().forget_settled(shown.as_deref_mut());
            }
        }
    }

    /// Opens a lane as [`LaneStore::open_lane`] does; the record is written
    /// as the store notifies. A worktree lane's worktree is made in the
    /// background ([`Workbench::open_worktree_lane`], whose task says when
    /// and whether): its path is the store's once made
    /// ([`LaneStore::worktree`]).
    #[allow(dead_code)] // `lane.open` and New agent terminal (cards 19, 20) call it.
    pub(crate) fn open_lane(
        &mut self,
        name: Arc<str>,
        agent: Arc<str>,
        session: Option<Arc<str>>,
        kind: LaneKind,
        backing: Backing,
        cx: &mut Context<Self>,
    ) -> Result<LaneId, Refused> {
        if backing == Backing::Worktree {
            let (id, made) = self.open_worktree_lane(name, agent, session, kind, cx)?;
            cx.spawn(async move |_, _| match made.await {
                Ok(_) => {}
                Err(lane_worktree::MadeError::Git(error)) => {
                    log::warn!("lane {}: {error}", id.get())
                }
                Err(error) => log::warn!("lane {}: {error:?}", id.get()),
            })
            .detach();
            return Ok(id);
        }
        let started = SystemTime::now();
        let id = (self.lanes).update(cx, |store, cx| {
            let opened = store.open_lane(name, agent, session, kind, backing, started);
            if opened.is_ok() {
                cx.notify();
            }
            opened
        })?;
        Ok(id)
    }

    /// The record as this window's lanes stand: each lane, the next number,
    /// and each lane's undecided work, its hunks detached with their
    /// buffer's text as base, the API chat's own in lane 1's. Work on a
    /// buffer no longer at hand isn't in it.
    pub(crate) fn lane_record(&mut self, cx: &mut Context<Self>) -> LaneRecord {
        let editors = self.file_editors(cx);
        let mut patches: BTreeMap<LaneId, LanePatch> = BTreeMap::new();
        self.lanes.update(cx, |store, cx| {
            for (id, work) in &mut store.work {
                let files = &mut patches.entry(*id).or_default().files;
                // A worktree lane's turns are rebuilt from its revisions
                // and ledger.
                let worktree = store.worktrees.contains_key(id);
                for turn in work.turns.iter_mut().filter(|_| !worktree) {
                    let changeset = &mut turn.changeset;
                    with_editors(&editors, &mut turn.made, cx, |set| {
                        files.extend(detach_turn(changeset, set));
                    });
                    files.extend(turn_detached(turn));
                }
                let mut made = Made::lending(store.buffers.clone());
                with_editors(&editors, &mut made, cx, |set| {
                    for loose in &work.loose {
                        let Some(path) = &loose.path else {
                            continue;
                        };
                        if let Some(detached) = &loose.detached {
                            let change = PatchChange::from_hunks(detached.base(), detached.hunks());
                            files.extend(change.map(|change| PatchFile {
                                path: path.clone(),
                                change,
                            }));
                            continue;
                        }
                        let Some(buffer) = set.buffer_mut(loose.buffer) else {
                            continue;
                        };
                        let change =
                            PatchChange::detach(&loose.proposal.borrow(), buffer.current());
                        files.extend(change.map(|change| PatchFile {
                            path: path.clone(),
                            change,
                        }));
                    }
                });
                files.extend(work.detached.iter().cloned());
            }
        });
        if let Some(state) = self.ai_changes.as_mut()
            && let Some(id) = state.lane
            && !self.lanes.read(cx).worktrees.contains_key(&id)
        {
            let changeset = &mut state.changeset;
            let mut files = with_editors(&editors, &mut state.made, cx, |set| {
                detach_turn(changeset, set)
            });
            files.extend(turn_detached(state));
            patches.entry(id).or_default().files.extend(files);
        }
        let chat = self.chat_work(None, cx);
        let mut made = Made::lending(self.lane_buffers(cx));
        let mut files = with_editors(&editors, &mut made, cx, |set| detach_chat(&chat, set));
        files.extend(self.lanes.read(cx).chat_detached_files());
        patches.entry(chat_lane()).or_default().files.extend(files);
        patches.retain(|_, patch| !patch.is_empty());
        let store = self.lanes.read(cx);
        LaneRecord {
            lanes: store.lanes.iter().cloned().collect(),
            next: store.lanes.next_number(),
            patches,
            accepted: store.accepted(),
            worktrees: store.worktree_record(),
            cleared: store.worktree_jobs.cleared.clone(),
        }
    }

    /// Runs `change` on the lane store for lane `id`; a lane it moves into
    /// `PendingReview` says so in a toast, but for the chat's, naming how
    /// many files have hunks to decide, pending or stale.
    fn update_lane<R>(
        &mut self,
        id: LaneId,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut LaneStore, &mut Context<LaneStore>) -> R,
    ) -> R {
        let state_of = |store: &LaneStore| store.lane(id).map(|lane| lane.state);
        let before = state_of(self.lanes.read(cx));
        let result = self.lanes.update(cx, change);
        let store = self.lanes.read(cx);
        // The chat's own changes are reviewed in the chat.
        if id != chat_lane()
            && before != Some(LaneState::PendingReview)
            && state_of(store) == Some(LaneState::PendingReview)
            && let Some(summary) = store.summaries().into_iter().find(|s| s.id == id)
        {
            let files = (summary.files.iter())
                .filter(|(_, c)| c.pending + c.stale > 0)
                .count();
            crate::workbench::toast::show_lane_review(cx, id, &summary.name, files);
        }
        result
    }

    /// Counts every lane's hunks again, following the open editors'
    /// decisions, and moves each lane's state by what it finds.
    pub(crate) fn sync_lanes(&mut self, cx: &mut Context<Self>) {
        self.sync_lane_buffers(cx);
        let editors = self.file_editors(cx);
        self.follow_lane_editors(&editors, cx);
        let ids: Vec<LaneId> = (self.lanes.read(cx).lanes.iter())
            .map(|lane| lane.id)
            .collect();
        for id in ids {
            let tally = self.tally(id, &editors, cx);
            self.update_lane(id, cx, |store, cx| {
                if store.recount(id, tally) {
                    cx.notify();
                }
            });
        }
    }

    /// Follows the proposal events of `editors`, the open ones, and no
    /// others: a hunk decided in any counts its lane again. A diff view's
    /// working side among them is followed for its edits too, as a tab is
    /// (`Workbench::editor_changed`): text edited under a hunk can make
    /// it stale.
    fn follow_lane_editors(&mut self, editors: &[Entity<EditorView>], cx: &mut Context<Self>) {
        let live: HashSet<EntityId> = editors.iter().map(Entity::entity_id).collect();
        let followed = &self.lanes.read(cx).followed;
        let new: Vec<Entity<EditorView>> = (editors.iter())
            .filter(|editor| !followed.contains_key(&editor.entity_id()))
            .cloned()
            .collect();
        let tabs = self.open_editors(cx);
        let subscriptions: Vec<(EntityId, Vec<Subscription>)> = (new.iter())
            .map(|editor| {
                let mut subscriptions =
                    vec![
                        cx.subscribe(editor, |workbench, editor, event: &ProposalEvent, cx| {
                            // An accept in a diff view's working side dirties a
                            // buffer no tab shows, which hot exit doesn't back
                            // up: its tab opens at once, as one opens before a
                            // decision made elsewhere.
                            if matches!(
                                event,
                                ProposalEvent::Accepted { .. }
                                    | ProposalEvent::AcceptedNoChange { .. }
                            ) {
                                let buffer = editor.read(cx).model().buffer().id();
                                workbench.open_lane_tabs([buffer], cx);
                            }
                            workbench.sync_lanes(cx)
                        }),
                    ];
                if !tabs.contains(editor) {
                    subscriptions.push(cx.observe(editor, |workbench, _, cx| {
                        if workbench.ai_changes.is_some() {
                            workbench.sync_ai_changes(cx);
                        } else {
                            workbench.sync_lanes(cx);
                        }
                    }));
                }
                (editor.entity_id(), subscriptions)
            })
            .collect();
        self.lanes.update(cx, |store, _| {
            store.followed.retain(|id, _| live.contains(id));
            store.followed.extend(subscriptions);
        });
    }

    /// Lane `id`'s hunks: its kept turns', the shown turn's if it's the
    /// lane's, the API chat's own work if it's lane 1, its restored work
    /// and its loose proposals'. Kept turns resolved and proposals
    /// decided leave its work, settled.
    fn tally(
        &mut self,
        id: LaneId,
        editors: &[Entity<EditorView>],
        cx: &mut Context<Self>,
    ) -> Tally {
        let mut tally = Tally::default();
        // In turn order: the kept turns, the shown one, the API chat's own
        // work, then the loose proposals.
        self.lanes.update(cx, |store, cx| {
            let Some(work) = store.work.get_mut(&id) else {
                return;
            };
            let mut worktree = store.worktrees.get_mut(&id);
            work.turns.retain_mut(|turn| {
                let entries = with_editors(editors, &mut turn.made, cx, |set| {
                    // What a tab closed from here on is followed by.
                    turn.changeset.observe(set);
                    // A worktree lane's decisions go in its ledger before a
                    // turn they resolve leaves its work.
                    if let Some(worktree) = worktree.as_deref_mut() {
                        worktree.observe(&mut turn.changeset, set);
                    }
                    turn.changeset.files(set)
                });
                tally.add_entries(&entries);
                let resolved = resolved(&entries);
                if resolved {
                    for entry in &entries {
                        tally.settle(Some(&entry.path), entry.counts);
                    }
                }
                !resolved
            });
        });
        if let Some(state) = (self.ai_changes.as_mut()).filter(|state| state.lane == Some(id)) {
            let entries = self.lanes.update(cx, |store, cx| {
                let worktree = store.worktrees.get_mut(&id);
                with_editors(editors, &mut state.made, cx, |set| {
                    if let Some(worktree) = worktree {
                        state.changeset.observe(set);
                        worktree.observe(&mut state.changeset, set);
                    }
                    state.changeset.files(set)
                })
            });
            tally.add_entries(&entries);
        }
        if id == chat_lane() {
            let chat = self.chat_work(Some(&mut tally), cx);
            let mut made = Made::default();
            with_editors(editors, &mut made, cx, |set| {
                for work in &chat {
                    match work {
                        ChatWork::Existing { path, proposal } => {
                            let proposal = proposal.borrow();
                            let buffer = set.buffer_mut(proposal.buffer());
                            tally.add(Some(path), proposal_counts(&proposal, buffer));
                        }
                        ChatWork::New { path, .. } => tally.add(Some(path), NEW_PENDING),
                    }
                }
            });
        }
        self.lanes.update(cx, |store, cx| {
            let Some(work) = store.work.get_mut(&id) else {
                return;
            };
            // A whole-file operation's file open in an editor is checked
            // against its buffer, unsaved edits and all, as it is counted.
            let ops: HashSet<PathBuf> = (work.detached.iter())
                .filter(|file| !matches!(file.change, PatchChange::Hunks { .. }))
                .map(|file| file.path.clone())
                .collect();
            let open = open_texts(editors, &ops, cx);
            for file in &mut work.detached {
                if let Some(text) = open.get(&file.path) {
                    file.change = (file.change.clone()).rechecked(&FileNow::Text(text.clone()));
                }
                tally.add(Some(&file.path), file.change.counts());
            }
            let mut made = Made::lending(store.buffers.clone());
            with_editors(editors, &mut made, cx, |set| {
                work.loose.retain_mut(|loose| {
                    let proposal = loose.proposal.borrow();
                    let mut buffer = set.buffer_mut(loose.buffer);
                    let counts = proposal_counts(&proposal, buffer.as_deref_mut());
                    if let Some(buffer) = buffer {
                        loose.saved = Some((buffer.snapshot(), proposal.clone()));
                    }
                    tally.add(loose.path.as_ref(), counts);
                    let decided = counts.pending + counts.stale == 0;
                    if decided {
                        tally.settle(loose.path.as_ref(), counts);
                    }
                    !decided
                });
            });
        });
        tally
    }
}

/// Rejects every undecided hunk of `turn`, through `editors` where they
/// hold its buffers: how many are still undecided after.
fn reject_turn(turn: &mut AiChanges, editors: &[Entity<EditorView>], cx: &mut gpui::App) -> usize {
    let entries = with_editors(editors, &mut turn.made, cx, |set| {
        // A file whose buffer is gone reports a conflict here, and is
        // rejected below.
        let _ = turn.changeset.reject_all(set);
        turn.changeset.files(set)
    });
    turn.changeset.forget_detached();
    let mut remaining = 0;
    for entry in &entries {
        match turn.changeset.proposal(&entry.path) {
            Some((_, proposal)) => {
                let mut proposal = proposal.borrow_mut();
                proposal.reject_undecided();
                remaining += undecided(&proposal);
            }
            // A new file, rejected without a buffer.
            None => remaining += entry.counts.pending,
        }
    }
    remaining
}

/// A new file pending, counted as its changeset counts it: one hunk.
const NEW_PENDING: Counts = Counts {
    hunks: 1,
    pending: 1,
    accepted: 0,
    rejected: 0,
    stale: 0,
};

impl Workbench {
    /// The API chat's own work in lane 1's ([`ChatProposals::lane_work`]):
    /// its undecided proposals the AI Changes panel's turn doesn't hold,
    /// if that's lane 1's, as lane 1 counts and records that turn already.
    /// Every chat's lane 1 holds ([`LaneStore::follow_chat`]). Counting
    /// (`settle`) settles what left the work decided, each once, and lets go
    /// of a replaced chat with nothing left to decide, settle or show.
    fn chat_work(
        &mut self,
        mut settle: Option<&mut Tally>,
        cx: &mut Context<Self>,
    ) -> Vec<ChatWork> {
        let chats = self.lanes.read(cx).chats.clone();
        let mut shown = (self.ai_changes.as_mut())
            .filter(|state| state.lane == Some(chat_lane()))
            .map(|state| &mut state.changeset);
        let mut work = Vec::new();
        let mut spent = Vec::new();
        for (ix, chat) in chats.iter().enumerate() {
            let mut proposals = chat.borrow_mut();
            let held = proposals.lane_work(shown.as_deref_mut());
            let Some(tally) = settle.as_deref_mut() else {
                work.extend(held);
                continue;
            };
            for (path, counts) in proposals.settle_lane_work(shown.as_deref_mut()) {
                tally.settle(Some(&path), counts);
            }
            let showing =
                (shown.as_deref()).is_some_and(|shown| proposals.has_turn(shown.turn_id()));
            if held.is_empty() && !showing && ix + 1 < chats.len() {
                spent.push(chat.clone());
            }
            work.extend(held);
        }
        if !spent.is_empty() {
            self.lanes.update(cx, |store, _| {
                (store.chats).retain(|chat| !spent.iter().any(|gone| Rc::ptr_eq(gone, chat)));
            });
        }
        work
    }
}

/// The API chat's own work as the record keeps it: a new file with its
/// text, an existing one's hunks detached from its buffer. A proposal whose
/// buffer is gone isn't kept.
fn detach_chat(chat: &[ChatWork], set: &mut impl BufferSet) -> Vec<PatchFile> {
    (chat.iter())
        .filter_map(|work| {
            let (path, change) = match work {
                ChatWork::Existing { path, proposal } => {
                    let proposal = proposal.borrow();
                    let buffer = set.buffer_mut(proposal.buffer())?;
                    (path, PatchChange::detach(&proposal, buffer.current())?)
                }
                ChatWork::New { path, text } => (
                    path,
                    PatchChange::New {
                        text: text.clone(),
                        stale: false,
                    },
                ),
            };
            Some(PatchFile {
                path: path.clone(),
                change,
            })
        })
        .collect()
}

/// The editor of `editors` holding buffer `id`.
fn editor_holding(
    editors: &[Entity<EditorView>],
    id: BufferId,
    cx: &gpui::App,
) -> Option<Entity<EditorView>> {
    (editors.iter())
        .find(|editor| editor.read(cx).model().buffer().id() == id)
        .cloned()
}

/// The editor of `editors` on the file `path`.
fn editor_on(
    editors: &[Entity<EditorView>],
    path: &Path,
    cx: &gpui::App,
) -> Option<Entity<EditorView>> {
    (editors.iter())
        .find(|editor| editor.read(cx).model().path() == Some(path))
        .cloned()
}

/// [`Workbench::reach`] for the file `path` of `turn`.
fn reach_file(
    turn: &mut AiChanges,
    path: &Path,
    editors: &[Entity<EditorView>],
    cx: &mut gpui::App,
) -> Reach {
    let Some((buffer, proposal)) = turn.changeset.proposal(path) else {
        return match turn.changeset.new_file_text(path) {
            Some(_) => Reach::NewFile,
            None => Reach::No,
        };
    };
    if let Some(editor) = editor_holding(editors, buffer, cx) {
        return Reach::Editor(editor, proposal);
    }
    let Some(editor) = editor_on(editors, path, cx) else {
        return match path.is_file() {
            true => Reach::Closed(path.to_owned()),
            false => Reach::No,
        };
    };
    let id = editor.read(cx).model().buffer().id();
    let changeset = &mut turn.changeset;
    let followed = with_editors(editors, &mut turn.made, cx, |set| {
        follow_turn_file(changeset, set, path, id).is_ok()
    });
    match followed {
        true => Reach::Editor(editor, proposal),
        false => Reach::No,
    }
}

/// `turn`'s files detached as their last editor closed, as the record
/// keeps them: their undecided hunks.
fn turn_detached(turn: &AiChanges) -> impl Iterator<Item = PatchFile> + '_ {
    (turn.changeset.detached()).filter_map(|(path, base, hunks)| {
        Some(PatchFile {
            path: path.to_owned(),
            change: PatchChange::from_hunks(base, hunks)?,
        })
    })
}

/// `changeset`'s undecided files as the record keeps them: a new file
/// with its text, a deletion with the text it was made against, an
/// existing one's hunks detached from its buffer. A file
/// whose buffer is gone isn't kept here ([`turn_detached`] keeps its
/// hunks, if they were detached as it closed).
fn detach_turn(changeset: &mut Changeset, set: &mut impl BufferSet) -> Vec<PatchFile> {
    let entries = changeset.files(set);
    (entries.into_iter())
        .filter(|entry| entry.counts.pending + entry.counts.stale > 0)
        .filter_map(|entry| {
            let change = if entry.is_new {
                PatchChange::New {
                    text: changeset.new_file_text(&entry.path)?.to_owned(),
                    stale: entry.counts.stale > 0,
                }
            } else if entry.is_deleted {
                PatchChange::Deleted {
                    expected: changeset.deleted_file_text(&entry.path)?.to_owned(),
                    stale: entry.counts.stale > 0,
                }
            } else {
                let (buffer, proposal) = changeset.proposal(&entry.path)?;
                let buffer = set.buffer_mut(buffer)?;
                PatchChange::detach(&proposal.borrow(), buffer.current())?
            };
            Some(PatchFile {
                path: entry.path,
                change,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "lanes_tests.rs"]
pub(crate) mod lanes_tests;
