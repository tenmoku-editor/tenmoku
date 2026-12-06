//! Worktree lanes ([`super`]): a real repository and lane worktrees, their
//! revisions projected onto the lanes' buffers through the workbench's own
//! [`BufferSet`], decisions kept in the ledger across a restart, and a turn
//! end an External lane's host signals.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};

use fe_buffer::{HunkStatus, Origin};
use fe_editor::{
    BufferSet, Changeset, Counts,
    lane::{Backing, Lane, LaneId, LaneKind, LaneState, Lanes},
};
use fe_git::{Grant, Repo};
use gpui::{App, Entity, TestAppContext, VisualTestContext};

use super::{
    Decision, Freeze, LaneWorktree, Ledger, LedgerChange, MadeError, RevisionFile, WorktreeRefs,
};
use crate::{
    Workbench,
    ai_changes_buffers::{Editors, Made, with_editors},
    ai_changes_panel::AiChangesOp,
    lane_buffers::SharedLaneBuffers,
    lane_record::{
        LaneRecord, RECORD, RecordWorker,
        lane_record_tests::{close, draw, set_root, setup},
        read_record, record_dir, write_record,
    },
    tests::{committed_repo, git, open_root},
};

const TEXT: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
const AGENT: &str = "acp.claude-agent";

fn origin() -> Origin {
    Origin::Ai {
        agent: AGENT.into(),
        session: "s1".into(),
    }
}

fn two() -> LaneId {
    LaneId::from_number(2).unwrap()
}

/// A repository holding `a.txt` (`TEXT`) and `b.txt`, committed.
fn repo() -> tempfile::TempDir {
    committed_repo(&[("a.txt", TEXT), ("b.txt", "bee\n")])
}

/// The refs under `refs/tenmoku/`, by name.
fn tenmoku_refs(root: &Path) -> BTreeSet<String> {
    let out = git(
        root,
        &["for-each-ref", "--format=%(refname)", "refs/tenmoku/"],
    );
    out.lines().map(str::to_owned).collect()
}

/// Lane `lane`'s worktree of the repository at `root`, kept in `state`.
fn make(root: &Path, state: &Path, lane: LaneId) -> LaneWorktree {
    let repo = Repo::discover(root).unwrap().unwrap();
    let key = kiln::core::layout::layout_key(root);
    let refs = LaneWorktree::make(&repo, &record_dir(state, root), &key, lane).unwrap();
    LaneWorktree::restored(lane, refs, Ledger::default())
}

/// What the agent writes in its worktree: `a.txt` with `from` as `to`.
fn agent_edits(worktree: &LaneWorktree, from: &str, to: &str) {
    let path = worktree.refs.path.join("a.txt");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// Freezes `worktree` as its next revision and reads that revision's
/// files through `root`'s repository.
fn freeze(worktree: &mut LaneWorktree, root: &Path) -> (u32, Vec<RevisionFile>) {
    let grant = Grant::new();
    let Freeze::Frozen(revision) = LaneWorktree::freeze(&worktree.refs, &grant).unwrap() else {
        panic!("a new revision");
    };
    let k = revision.k;
    worktree.push(revision);
    let repo = Repo::discover(root).unwrap().unwrap();
    (
        k,
        LaneWorktree::revision_files(&worktree.refs, &repo, k).unwrap(),
    )
}

/// Runs `f` over the workbench's own buffer set, no editor open, the
/// lanes' buffers `lanes` lent (the files it loads are theirs after).
fn with_set<R>(
    lanes: &SharedLaneBuffers,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut Editors<'_, '_>) -> R,
) -> R {
    cx.update(|cx: &mut App| {
        let mut made = Made::lending(lanes.clone());
        with_editors(&[], &mut made, cx, |set| f(set))
    })
}

/// Each hunk of `path`'s proposal in `changeset`: its status and old and
/// new texts.
fn hunks(
    changeset: &Changeset,
    path: &Path,
    set: &mut impl BufferSet,
) -> Vec<(HunkStatus, String, String)> {
    let Some((buffer, proposal)) = changeset.proposal(path) else {
        return Vec::new();
    };
    let buffer = set.buffer_mut(buffer).unwrap();
    (proposal.borrow().hunks(buffer.current()).into_iter())
        .map(|hunk| {
            (
                hunk.status,
                hunk.old_text.to_string(),
                hunk.new_text.to_string(),
            )
        })
        .collect()
}

/// Decides the hunk of `path` whose new text is `new` (accepting or
/// rejecting it), and has the ledger read the decision.
fn decide(
    worktree: &mut LaneWorktree,
    changeset: &mut Changeset,
    path: &Path,
    new: &str,
    accept: bool,
    set: &mut impl BufferSet,
) {
    let (buffer, proposal) = changeset.proposal(path).unwrap();
    let id = {
        let buf = set.buffer_mut(buffer).unwrap();
        let hunks = proposal.borrow().hunks(buf.current());
        hunks.iter().find(|hunk| &*hunk.new_text == new).unwrap().id
    };
    if accept {
        changeset.accept_hunk(set, path, id).unwrap();
    } else {
        changeset.reject_hunk(set, path, id).unwrap();
    }
    worktree.observe(changeset, set);
}

/// `worktree` written to the record in `state` and read back, as a
/// restart finds it.
fn restarted(worktree: &LaneWorktree, root: &Path, state: &Path) -> LaneWorktree {
    let dir = record_dir(state, root);
    let mut lanes = Lanes::new();
    for (name, backing) in [
        ("Chat", Backing::Shared),
        ("Claude Agent", Backing::Worktree),
    ] {
        let kind = LaneKind::External { host: "acp".into() };
        lanes.open(
            name.into(),
            AGENT.into(),
            None,
            kind,
            backing,
            SystemTime::now(),
        );
    }
    let record = LaneRecord {
        lanes: lanes.iter().cloned().collect(),
        worktrees: BTreeMap::from([(
            worktree.lane,
            (worktree.refs.clone(), worktree.ledger.clone()),
        )]),
        ..LaneRecord::default()
    };
    write_record(&dir, &record).unwrap();
    let (refs, ledger) = read_record(&dir)
        .unwrap()
        .unwrap()
        .worktrees
        .remove(&worktree.lane)
        .unwrap();
    LaneWorktree::restored(worktree.lane, refs, ledger)
}

/// Revision `k`'s files read again, as a restart reads them.
fn reread(refs: &WorktreeRefs, root: &Path, k: u32) -> Vec<RevisionFile> {
    let repo = Repo::discover(root).unwrap().unwrap();
    LaneWorktree::revision_files(refs, &repo, k).unwrap()
}

#[gpui::test]
fn a_rejected_hunk_is_not_resurrected_by_the_next_revision_or_a_restart(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let mut worktree = make(root.path(), state.path(), two());
    let lanes = SharedLaneBuffers::default();

    // r1 changes `two`; the user rejects it. It stays in the worktree.
    agent_edits(&worktree, "two", "TWO");
    let (k, files) = freeze(&mut worktree, root.path());
    assert_eq!(k, 1);
    with_set(&lanes, cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        assert_eq!(r1.turn_id(), "lane-2-r1");
        let shown = hunks(&r1, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "two\n".into(), "TWO\n".into())]
        );
        decide(&mut worktree, &mut r1, &a, "TWO\n", false, set);
    });
    assert_eq!(worktree.undecided(), Vec::<u32>::new());

    // r2 changes `six`: its diff from r1 holds only that.
    agent_edits(&worktree, "six", "SIX");
    let (k, files) = freeze(&mut worktree, root.path());
    assert_eq!(k, 2);
    with_set(&lanes, cx, |set| {
        let r2 = worktree.project(2, &files, set, origin());
        let shown = hunks(&r2, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "six\n".into(), "SIX\n".into())]
        );
    });

    // A restart rebuilds the revisions with work undecided, as the ledger
    // says: r1 is done, and r2 still shows only `six`.
    let mut worktree = restarted(&worktree, root.path(), state.path());
    assert_eq!(worktree.undecided(), [2]);
    let r1_files = reread(&worktree.refs, root.path(), 1);
    let r2_files = reread(&worktree.refs, root.path(), 2);
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &r1_files, set, origin());
        assert!(r1.files(set).is_empty(), "the rejected hunk stays rejected");
        let r2 = worktree.project(2, &r2_files, set, origin());
        let shown = hunks(&r2, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "six\n".into(), "SIX\n".into())]
        );
    });
}

#[gpui::test]
fn an_accepted_hunk_is_not_turned_into_a_conflict(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let mut worktree = make(root.path(), state.path(), two());
    let lanes = SharedLaneBuffers::default();

    // r1 changes `two` and `six`; the user accepts `two` only.
    agent_edits(&worktree, "two", "TWO");
    agent_edits(&worktree, "six", "SIX");
    let (_, files) = freeze(&mut worktree, root.path());
    let accepted = with_set(&lanes, cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        decide(&mut worktree, &mut r1, &a, "TWO\n", true, set);
        let buffer = r1.proposal(&a).unwrap().0;
        set.buffer_mut(buffer).unwrap().text().to_string()
    });
    assert_eq!(accepted, TEXT.replace("two", "TWO"));

    // r2 changes `three`, beside the accepted hunk: it is placed around it,
    // pending, not a conflict.
    agent_edits(&worktree, "three", "THREE");
    let (_, files) = freeze(&mut worktree, root.path());
    with_set(&lanes, cx, |set| {
        let r2 = worktree.project(2, &files, set, origin());
        let shown = hunks(&r2, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "three\n".into(), "THREE\n".into())]
        );
    });

    // A restart, the accept saved: r1 rebuilt shows `six` pending, and not
    // the accepted `two` again, as a conflict or otherwise.
    fs::write(&a, &accepted).unwrap();
    let mut worktree = restarted(&worktree, root.path(), state.path());
    assert_eq!(worktree.undecided(), [1, 2]);
    let files = reread(&worktree.refs, root.path(), 1);
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        let shown = hunks(&r1, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "six\n".into(), "SIX\n".into())]
        );
        let counts = r1.summary(set).counts;
        assert_eq!(
            counts,
            Counts {
                hunks: 1,
                pending: 1,
                ..Counts::default()
            }
        );
    });
    let LedgerChange::Hunks { hunks } = &worktree.ledger.revisions[&1][0].change else {
        panic!("a.txt's hunks");
    };
    let decisions: Vec<Decision> = hunks.iter().map(|hunk| hunk.decision).collect();
    assert_eq!(decisions, [Decision::Accepted, Decision::Pending]);
}

#[test]
fn refs_are_made_under_the_roots_layout_key_and_only_those_cleared() {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    // Another root of the same repository, a linked worktree, owns a lane 2
    // of its own: refs are shared by every worktree of a repository.
    let other = root.path().with_extension("other");
    git(
        root.path(),
        &["worktree", "add", "-q", "--detach", other.to_str().unwrap()],
    );
    let key = kiln::core::layout::layout_key(root.path());
    let other_key = kiln::core::layout::layout_key(&other);
    assert_ne!(key, other_key);

    let mut ours = make(root.path(), state.path(), two());
    let mut three = make(root.path(), state.path(), LaneId::from_number(3).unwrap());
    let mut theirs = make(&other, state.path(), two());
    assert_eq!(
        ours.refs.path,
        record_dir(state.path(), root.path()).join("2")
    );
    for worktree in [&mut ours, &mut three, &mut theirs] {
        agent_edits(worktree, "one", "ONE");
        freeze(worktree, root.path());
    }
    agent_edits(&ours, "two", "TWO");
    freeze(&mut ours, root.path());
    let all = BTreeSet::from([
        format!("refs/tenmoku/lanes/{key}/2/r1"),
        format!("refs/tenmoku/lanes/{key}/2/r2"),
        format!("refs/tenmoku/lanes/{key}/3/r1"),
        format!("refs/tenmoku/lanes/{other_key}/2/r1"),
    ]);
    assert_eq!(tenmoku_refs(root.path()), all);

    // Clearing our lane 2 removes its worktree and its refs, and no other
    // lane's, nor the other root's lane 2's.
    let repo = Repo::discover(root.path()).unwrap().unwrap();
    LaneWorktree::clear(&ours.refs, &repo).unwrap();
    assert!(!ours.refs.path.exists());
    assert!(three.refs.path.exists() && theirs.refs.path.exists());
    let kept = BTreeSet::from([
        format!("refs/tenmoku/lanes/{key}/3/r1"),
        format!("refs/tenmoku/lanes/{other_key}/2/r1"),
    ]);
    assert_eq!(tenmoku_refs(root.path()), kept);
    fs::remove_dir_all(&other).ok();
}

#[gpui::test]
fn a_turn_end_from_an_external_worktree_lanes_host_freezes_and_projects_a_turn(
    cx: &mut TestAppContext,
) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    setup(cx, state.path(), root.path());
    let (workbench, cx) = open_root(cx, root.path());
    crate::tests::trust(&workbench, cx);
    draw(cx);

    // Claude Agent's lane, as the workbench makes it when its chat starts.
    let id = workbench
        .update(cx, |workbench, cx| {
            workbench.open_lane(
                "Claude Agent".into(),
                AGENT.into(),
                Some("s1".into()),
                LaneKind::External { host: "acp".into() },
                Backing::Worktree,
                cx,
            )
        })
        .unwrap();
    draw(cx);
    let path = workbench.read_with(cx, |workbench, cx| {
        workbench
            .lanes
            .read(cx)
            .worktree(id)
            .map(|worktree| worktree.refs.path.clone())
    });
    let path = path.expect("the lane's worktree is made");
    assert_eq!(path, record_dir(state.path(), root.path()).join("2"));

    // The agent writes its worktree; its prompt response ends the turn.
    fs::write(path.join("a.txt"), TEXT.replace("five", "FIVE")).unwrap();
    fs::write(path.join("new.txt"), "fresh\n").unwrap();
    fs::remove_file(path.join("b.txt")).unwrap();
    end_turn(&workbench, id, cx);

    let key = kiln::core::layout::layout_key(root.path());
    let r1 = format!("refs/tenmoku/lanes/{key}/2/r1");
    assert_eq!(tenmoku_refs(root.path()), BTreeSet::from([r1]));
    let (lane, summary, turns) = workbench.read_with(cx, |workbench, cx| {
        let store = workbench.lanes.read(cx);
        let summary = store.summaries().into_iter().find(|s| s.id == id).unwrap();
        (
            store.lane(id).cloned().unwrap(),
            summary,
            store.turn_ids(id),
        )
    });
    assert_eq!(turns, ["lane-2-r1"]);
    assert_eq!(lane.state, LaneState::PendingReview);
    assert!(lane.revision.is_some());
    let mut files: Vec<(PathBuf, usize)> = (summary.files.iter())
        .map(|(path, counts)| (path.clone(), counts.pending))
        .collect();
    files.sort();
    let expected = [
        (a.clone(), 1),
        (root.path().join("b.txt"), 1),
        (root.path().join("new.txt"), 1),
    ];
    assert_eq!(files, expected);
    // Proposed under the lane's origin, so its lane claims it.
    let origins = workbench.read_with(cx, |workbench, cx| {
        workbench.lanes.read(cx).turn_origins(id)
    });
    assert_eq!(origins, [origin()]);
    // Nothing reached the user's files.
    assert_eq!(fs::read_to_string(&a).unwrap(), TEXT);
    assert!(root.path().join("b.txt").exists() && !root.path().join("new.txt").exists());

    // A turn end with nothing new freezes no revision.
    end_turn(&workbench, id, cx);
    assert_eq!(tenmoku_refs(root.path()).len(), 1);
}

/// Lane `id`'s host signals its turn's end, as an ACP prompt response
/// will, and the freeze it starts lands.
fn end_turn(workbench: &Entity<Workbench>, id: LaneId, cx: &mut VisualTestContext) {
    let ended = workbench.update(cx, |workbench, cx| workbench.end_worktree_turn(id, cx));
    ended.detach();
    draw(cx);
}

// --- The review's findings ------------------------------------------------------

/// A workbench on `root`, trusted, its lanes' record kept in `state`.
pub(super) fn workbench_on<'a>(
    root: &Path,
    state: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    setup(cx, state, root);
    let (workbench, cx) = open_root(cx, root);
    crate::tests::trust(&workbench, cx);
    draw(cx);
    (workbench, cx)
}

/// Opens Claude Agent's worktree lane, without waiting for its worktree.
fn open_worktree_lane(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> (LaneId, gpui::Task<Result<PathBuf, MadeError>>) {
    workbench
        .update(cx, |workbench, cx| {
            workbench.open_worktree_lane(
                "Claude Agent".into(),
                AGENT.into(),
                Some("s1".into()),
                LaneKind::External { host: "acp".into() },
                cx,
            )
        })
        .unwrap()
}

/// Claude Agent's worktree lane, its worktree made: its id and path.
fn worktree_lane(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (LaneId, PathBuf) {
    let (id, made) = open_worktree_lane(workbench, cx);
    made.detach();
    draw(cx);
    (id, worktree_path(workbench, id, cx).expect("made"))
}

pub(super) fn worktree_path(
    workbench: &Entity<Workbench>,
    id: LaneId,
    cx: &mut VisualTestContext,
) -> Option<PathBuf> {
    workbench.read_with(cx, |workbench, cx| {
        let worktree = workbench.lanes.read(cx).worktree(id)?;
        Some(worktree.refs.path.clone())
    })
}

pub(super) fn lane_of(
    workbench: &Entity<Workbench>,
    id: LaneId,
    cx: &mut VisualTestContext,
) -> Option<Lane> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.lanes.read(cx).lane(id).cloned()
    })
}

fn turns(workbench: &Entity<Workbench>, id: LaneId, cx: &mut VisualTestContext) -> Vec<String> {
    workbench.read_with(cx, |workbench, cx| workbench.lanes.read(cx).turn_ids(id))
}

/// Clears lane `id`, as the Agents panel's Clear does.
fn clear(workbench: &Entity<Workbench>, id: LaneId, cx: &mut VisualTestContext) {
    workbench.update(cx, |workbench, cx| {
        workbench.lanes.update(cx, |store, cx| {
            assert!(store.clear(id).is_some(), "an ended lane");
            cx.notify();
        })
    });
    draw(cx);
}

/// The worktrees the record in `state` keeps to remove.
fn cleared_on_disk(root: &Path, state: &Path) -> Vec<PathBuf> {
    let record = read_record(&record_dir(state, root)).unwrap().unwrap();
    record.cleared.into_iter().map(|refs| refs.path).collect()
}

#[gpui::test]
fn turn_ends_overlapping_freeze_one_revision_at_a_time(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);

    // A second turn end, the worktree written again, before the first's
    // freeze is in: it waits for it, and finds nothing more to freeze.
    fs::write(path.join("a.txt"), TEXT.replace("two", "TWO")).unwrap();
    let first = workbench.update(cx, |workbench, cx| workbench.end_worktree_turn(id, cx));
    fs::write(path.join("b.txt"), "BEE\n").unwrap();
    let second = workbench.update(cx, |workbench, cx| workbench.end_worktree_turn(id, cx));
    first.detach();
    second.detach();
    draw(cx);
    let key = kiln::core::layout::layout_key(root.path());
    let r = |k: u32| format!("refs/tenmoku/lanes/{key}/2/r{k}");
    assert_eq!(tenmoku_refs(root.path()), BTreeSet::from([r(1)]));
    assert_eq!(turns(&workbench, id, cx), ["lane-2-r1"]);

    // The next write, the next turn end: r2, a turn of its own.
    fs::write(
        path.join("a.txt"),
        TEXT.replace("two", "TWO").replace("six", "SIX"),
    )
    .unwrap();
    end_turn(&workbench, id, cx);
    assert_eq!(tenmoku_refs(root.path()), BTreeSet::from([r(1), r(2)]));
    assert_eq!(turns(&workbench, id, cx), ["lane-2-r1", "lane-2-r2"]);
}

#[gpui::test]
fn a_freeze_asked_in_a_root_since_left_lands_nowhere(cx: &mut TestAppContext) {
    let (root, other, state) = (repo(), repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    cx.update(|_, cx| kiln_shell::trust::decide(other.path(), true, cx));
    let (id, path) = worktree_lane(&workbench, cx);

    fs::write(path.join("a.txt"), TEXT.replace("two", "TWO")).unwrap();
    let ended = workbench.update(cx, |workbench, cx| workbench.end_worktree_turn(id, cx));
    set_root(&workbench, other.path(), cx);
    ended.detach();
    draw(cx);
    assert!(lane_of(&workbench, id, cx).is_none());
    assert_eq!(worktree_path(&workbench, id, cx), None);
    assert!(turns(&workbench, id, cx).is_empty());
}

#[gpui::test]
fn a_worktree_made_after_its_root_is_left_is_removed_by_the_roots_next_owner(
    cx: &mut TestAppContext,
) {
    let (root, other, state) = (repo(), repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    cx.update(|_, cx| kiln_shell::trust::decide(other.path(), true, cx));
    let (id, made) = open_worktree_lane(&workbench, cx);
    // Git has made it; its completion lands once the window is in another
    // root (the make the test runs then finds it there).
    let path = make(root.path(), state.path(), id).refs.path;

    // Not a lane's there, and in the left root's record to remove, not
    // removed with a grant that went with the root.
    set_root(&workbench, other.path(), cx);
    made.detach();
    draw(cx);
    assert_eq!(worktree_path(&workbench, id, cx), None);
    assert!(path.exists());
    assert_eq!(
        cleared_on_disk(root.path(), state.path()),
        std::slice::from_ref(&path)
    );

    // The root's next owner removes it.
    set_root(&workbench, root.path(), cx);
    draw(cx);
    assert!(!path.exists());
    assert!(cleared_on_disk(root.path(), state.path()).is_empty());
}

/// Runs the work one task at a time, the record worker's when no task is
/// ready, until git has made the worktree at `path`: its completion isn't
/// taken in yet.
fn run_until_made(path: &Path, cx: &mut VisualTestContext) {
    while !path.exists() {
        if !cx.executor().tick() {
            let ran = cx.update(|_, cx| RecordWorker::of(cx).run_pending());
            assert!(ran > 0, "nothing left to run, and no worktree");
        }
    }
}

/// Where lane `id`'s worktree of the repository at `root` goes.
fn worktree_dir(root: &Path, state: &Path, id: LaneId) -> PathBuf {
    record_dir(state, root).join(id.get().to_string())
}

/// What `made` came to, its work and what it starts run.
fn outcome(
    made: gpui::Task<Result<PathBuf, MadeError>>,
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Result<PathBuf, MadeError> {
    let result = Rc::new(RefCell::new(None));
    let out = result.clone();
    workbench.update(cx, |_, cx| {
        cx.spawn(async move |_, _| *out.borrow_mut() = Some(made.await))
            .detach()
    });
    draw(cx);
    result.take().expect("done")
}

#[gpui::test]
fn a_worktree_made_is_not_removed_before_it_is_the_lanes(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, made) = open_worktree_lane(&workbench, cx);
    let path = worktree_dir(root.path(), state.path(), id);
    run_until_made(&path, cx);
    assert_eq!(worktree_path(&workbench, id, cx), None, "not taken in yet");

    // A cleanup now, as a save of the lanes runs.
    workbench.update(cx, |workbench, cx| workbench.clear_lane_worktrees(cx));
    assert_eq!(outcome(made, &workbench, cx).unwrap(), path);
    assert!(path.join("a.txt").exists());
    assert_eq!(worktree_path(&workbench, id, cx), Some(path));
    assert!(cleared_on_disk(root.path(), state.path()).is_empty());
}

#[gpui::test]
fn a_worktree_made_after_trust_went_is_not_the_lanes(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (mut app, mut b_app) = (cx.clone(), cx.clone());
    let (workbench, a_cx) = workbench_on(root.path(), state.path(), cx);
    let (id, made) = open_worktree_lane(&workbench, a_cx);
    // Git has made it; its completion lands once trust went.
    let path = worktree_dir(root.path(), state.path(), id);
    run_until_made(&path, a_cx);

    a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), false, cx));
    made.detach();
    draw(a_cx);
    assert_eq!(worktree_path(&workbench, id, a_cx), None);
    assert!(
        path.exists(),
        "kept to remove: nothing runs for the root now"
    );
    let jobs = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            let cleared = &workbench.lanes.read(cx).worktree_jobs.cleared;
            cleared
                .iter()
                .map(|refs| refs.path.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(jobs(&workbench, a_cx), std::slice::from_ref(&path));

    // The window closes, and nothing it held in memory is left: the
    // root's next owner removes it by the record.
    close(workbench, a_cx, &mut app);
    assert_eq!(
        cleared_on_disk(root.path(), state.path()),
        std::slice::from_ref(&path)
    );
    app.update(|cx| kiln_shell::trust::decide(root.path(), true, cx));
    let (_workbench, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert!(!path.exists());
    assert!(cleared_on_disk(root.path(), state.path()).is_empty());
}

#[gpui::test]
fn a_worktree_asked_for_as_trust_goes_is_not_started(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, made) = open_worktree_lane(&workbench, cx);
    // Before its write to the record has run.
    cx.update(|_, cx| kiln_shell::trust::decide(root.path(), false, cx));
    assert!(matches!(
        outcome(made, &workbench, cx),
        Err(MadeError::Refused)
    ));
    assert!(!worktree_dir(root.path(), state.path(), id).exists());
}

#[gpui::test]
fn a_worktree_that_cant_be_recorded_is_refused(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    // The record can't be written: a directory is in its place.
    let record = record_dir(state.path(), root.path()).join(RECORD);
    fs::remove_file(&record).ok();
    fs::create_dir_all(record.join("in-the-way")).unwrap();
    let (id, made) = open_worktree_lane(&workbench, cx);
    assert!(matches!(
        outcome(made, &workbench, cx),
        Err(MadeError::Refused)
    ));
    assert!(!worktree_dir(root.path(), state.path(), id).exists());
    assert!(lane_of(&workbench, id, cx).is_none());
}

#[cfg(unix)]
#[gpui::test]
fn a_worktree_whose_post_checkout_hook_fails_is_kept_until_removed(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    // The hook fails with the worktree made, and locks it, so it can't be
    // removed at once.
    let hook = root.path().join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\ngit worktree lock \"$PWD\"\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, made) = open_worktree_lane(&workbench, cx);
    let path = worktree_dir(root.path(), state.path(), id);
    assert!(matches!(
        outcome(made, &workbench, cx),
        Err(MadeError::Git(_))
    ));
    assert!(lane_of(&workbench, id, cx).is_none());
    assert!(path.join("a.txt").exists());
    assert_eq!(
        cleared_on_disk(root.path(), state.path()),
        std::slice::from_ref(&path)
    );

    // Unlocked, the next save removes it.
    fs::remove_file(&hook).unwrap();
    let held = path.to_str().unwrap();
    git(root.path(), &["worktree", "unlock", held]);
    workbench.update(cx, |workbench, cx| {
        workbench.lanes.update(cx, |_, cx| cx.notify())
    });
    draw(cx);
    assert!(!path.exists());
    assert!(cleared_on_disk(root.path(), state.path()).is_empty());
    let listed = git(root.path(), &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains(held), "{listed}");
}

#[gpui::test]
fn a_tree_check_asked_under_an_ownership_since_over_lands_nowhere(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    end_turn(&workbench, id, cx);
    assert_eq!(
        lane_of(&workbench, id, cx).unwrap().state,
        LaneState::Rejected
    );

    fs::write(path.join("a.txt"), TEXT.replace("two", "TWO")).unwrap();
    let checked = workbench.update(cx, |workbench, cx| {
        let checked = workbench.check_lane_tree(id, cx);
        // As trust going does: the ownership the check was asked under
        // is over.
        workbench
            .lanes
            .update(cx, |store, _| store.worktree_jobs.renew());
        checked
    });
    checked.detach();
    draw(cx);
    assert_eq!(
        lane_of(&workbench, id, cx).unwrap().state,
        LaneState::Rejected
    );
}

#[gpui::test]
fn decisions_after_a_rename_reach_the_ledger_and_a_restart(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (a, c) = (root.path().join("a.txt"), root.path().join("c.txt"));
    let mut worktree = make(root.path(), state.path(), two());
    agent_edits(&worktree, "two", "TWO");
    agent_edits(&worktree, "six", "SIX");
    let (_, files) = freeze(&mut worktree, root.path());

    // The user saves a.txt as c.txt, then rejects `TWO` there.
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        let (buffer, _) = r1.proposal(&a).unwrap();
        r1.rename_buffer(buffer, &c);
        decide(&mut worktree, &mut r1, &c, "TWO\n", false, set);
    });
    let file = &worktree.ledger.revisions[&1][0];
    assert_eq!(file.dest.as_deref(), Some(c.as_path()));
    let LedgerChange::Hunks { hunks: held } = &file.change else {
        panic!("a.txt's hunks");
    };
    let decisions: Vec<Decision> = held.iter().map(|hunk| hunk.decision).collect();
    assert_eq!(decisions, [Decision::Rejected, Decision::Pending]);

    // A restart rebuilds r1 on c.txt, where the file is now: `six` alone.
    fs::rename(&a, &c).unwrap();
    let mut worktree = restarted(&worktree, root.path(), state.path());
    let files = reread(&worktree.refs, root.path(), 1);
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let r1 = worktree.project(1, &files, set, origin());
        assert!(r1.proposal(&a).is_none());
        let shown = hunks(&r1, &c, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "six\n".into(), "SIX\n".into())]
        );
    });
}

#[gpui::test]
fn a_change_to_a_file_the_user_deleted_is_shown_whole_then_placed_once_back(
    cx: &mut TestAppContext,
) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let mut worktree = make(root.path(), state.path(), two());
    agent_edits(&worktree, "two", "TWO");
    let (_, files) = freeze(&mut worktree, root.path());
    let lanes = SharedLaneBuffers::default();

    // Gone when r1 is projected: a.txt is the lane's text as a new file,
    // counted, not left out, and stale: it can only be rejected.
    fs::remove_file(&a).unwrap();
    let mut r1 = with_set(&lanes, cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        let entry = r1.files(set).remove(0);
        assert!(entry.is_new && entry.counts.stale == 1);
        assert!(r1.accept_file(set, &a).is_err());
        worktree.observe(&mut r1, set);
        r1
    });
    assert_eq!(
        r1.new_file_text(&a),
        Some(TEXT.replace("two", "TWO").as_str())
    );
    assert_eq!(worktree.undecided(), [1]);

    // Back: placed on it as its hunk, the next time the lane is counted.
    fs::write(&a, TEXT).unwrap();
    with_set(&lanes, cx, |set| {
        worktree.observe(&mut r1, set);
        let shown = hunks(&r1, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "two\n".into(), "TWO\n".into())]
        );
        decide(&mut worktree, &mut r1, &a, "TWO\n", true, set);
    });
    assert_eq!(worktree.undecided(), Vec::<u32>::new());
}

#[gpui::test]
fn a_rejected_hunk_does_not_come_back_with_a_later_revision_of_a_file_the_user_deleted(
    cx: &mut TestAppContext,
) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let mut worktree = make(root.path(), state.path(), two());
    let lanes = SharedLaneBuffers::default();

    // r1 changes `two`; the user rejects it.
    agent_edits(&worktree, "two", "TWO");
    let (_, files) = freeze(&mut worktree, root.path());
    with_set(&lanes, cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        decide(&mut worktree, &mut r1, &a, "TWO\n", false, set);
    });

    // r2 changes `six`, with a.txt gone, no buffer of it left: shown
    // whole, the worktree's text (`TWO` in it), so it can't be accepted,
    // only rejected.
    agent_edits(&worktree, "six", "SIX");
    let (_, files) = freeze(&mut worktree, root.path());
    fs::remove_file(&a).unwrap();
    let lanes = SharedLaneBuffers::default();
    let mut r2 = with_set(&lanes, cx, |set| {
        let mut r2 = worktree.project(2, &files, set, origin());
        assert!(r2.accept_file(set, &a).is_err());
        worktree.observe(&mut r2, set);
        r2
    });
    assert!(!a.exists());
    assert_eq!(worktree.undecided(), [2]);

    // Back: r2 is its own hunk alone.
    fs::write(&a, TEXT).unwrap();
    with_set(&lanes, cx, |set| {
        worktree.observe(&mut r2, set);
        let shown = hunks(&r2, &a, set);
        assert_eq!(
            shown,
            [(HunkStatus::Pending, "six\n".into(), "SIX\n".into())]
        );
    });
}

#[gpui::test]
fn a_stale_hunk_of_a_file_the_user_deleted_is_not_accepted_after_a_restart(
    cx: &mut TestAppContext,
) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let mut worktree = make(root.path(), state.path(), two());
    agent_edits(&worktree, "two", "TWO");
    let (_, files) = freeze(&mut worktree, root.path());

    // The user edits `two`: stale. Then deletes the file.
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        let (buffer, _) = r1.proposal(&a).unwrap();
        let at = TEXT.find("two").unwrap();
        (set.buffer_mut(buffer).unwrap()).edit([(at..at + 3, "2")], Origin::User);
        worktree.observe(&mut r1, set);
    });
    fs::remove_file(&a).unwrap();

    // After a restart, shown whole: neither it nor its hunk accepted.
    let mut worktree = restarted(&worktree, root.path(), state.path());
    let files = reread(&worktree.refs, root.path(), 1);
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        assert!(r1.accept_file(set, &a).is_err());
        worktree.observe(&mut r1, set);
    });
    let LedgerChange::Hunks { hunks: held } = &worktree.ledger.revisions[&1][0].change else {
        panic!("a.txt's hunks");
    };
    assert_eq!(held[0].decision, Decision::Pending);
    assert!(held[0].stale);
    assert!(!a.exists());
}

#[gpui::test]
fn a_change_stale_once_is_stale_after_a_restart(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (a, new) = (root.path().join("a.txt"), root.path().join("new.txt"));
    let mut worktree = make(root.path(), state.path(), two());
    agent_edits(&worktree, "two", "TWO");
    fs::write(worktree.refs.path.join("new.txt"), "fresh\n").unwrap();
    let (_, files) = freeze(&mut worktree, root.path());

    // The user edits `two` and makes new.txt themselves: both go stale.
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        let (buffer, _) = r1.proposal(&a).unwrap();
        let at = TEXT.find("two").unwrap();
        (set.buffer_mut(buffer).unwrap()).edit([(at..at + 3, "2")], Origin::User);
        fs::write(&new, "mine\n").unwrap();
        worktree.observe(&mut r1, set);
        assert_eq!(hunks(&r1, &a, set)[0].0, HunkStatus::Stale);
    });

    // Both back as they were by the restart: still stale, never acceptable.
    fs::remove_file(&new).unwrap();
    let mut worktree = restarted(&worktree, root.path(), state.path());
    let files = reread(&worktree.refs, root.path(), 1);
    with_set(&SharedLaneBuffers::default(), cx, |set| {
        let mut r1 = worktree.project(1, &files, set, origin());
        let shown = hunks(&r1, &a, set);
        assert_eq!(shown, [(HunkStatus::Stale, "two\n".into(), "TWO\n".into())]);
        let made = (r1.files(set).into_iter())
            .find(|entry| entry.path == new)
            .unwrap();
        assert_eq!(made.counts.stale, 1);
    });
}

#[gpui::test]
fn an_empty_first_turn_ends_and_the_next_write_starts_another(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    assert_eq!(
        lane_of(&workbench, id, cx).unwrap().state,
        LaneState::Working
    );

    end_turn(&workbench, id, cx);
    let lane = lane_of(&workbench, id, cx).unwrap();
    assert_eq!(lane.state, LaneState::Rejected);
    assert!(lane.revision.is_some(), "the base's tree");
    assert!(tenmoku_refs(root.path()).is_empty());

    fs::write(path.join("a.txt"), TEXT.replace("two", "TWO")).unwrap();
    let checked = workbench.update(cx, |workbench, cx| workbench.check_lane_tree(id, cx));
    checked.detach();
    draw(cx);
    assert_eq!(
        lane_of(&workbench, id, cx).unwrap().state,
        LaneState::Working
    );
}

#[gpui::test]
fn a_cleared_lanes_worktree_stays_in_the_record_until_it_is_removed(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    end_turn(&workbench, id, cx);

    // Its removal fails: the repository isn't there.
    let (dot_git, away) = (root.path().join(".git"), root.path().join(".git-away"));
    fs::rename(&dot_git, &away).unwrap();
    clear(&workbench, id, cx);
    assert!(path.exists());
    assert_eq!(
        cleared_on_disk(root.path(), state.path()),
        std::slice::from_ref(&path)
    );

    // The next save tries again.
    fs::rename(&away, &dot_git).unwrap();
    workbench.update(cx, |workbench, cx| {
        workbench.lanes.update(cx, |_, cx| cx.notify())
    });
    draw(cx);
    assert!(!path.exists());
    assert!(cleared_on_disk(root.path(), state.path()).is_empty());
}

#[gpui::test]
fn a_restored_worktree_lane_cleared_at_once_is_removed(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (mut app, mut b_app) = (cx.clone(), cx.clone());
    let (workbench, a_cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, a_cx);
    end_turn(&workbench, id, a_cx);
    close(workbench, a_cx, &mut app);

    // The next window takes the record, restoring the lane, and clears
    // it: removed with the root's own grant, not one its rebuild set.
    let (workbench, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert_eq!(worktree_path(&workbench, id, b_cx), Some(path.clone()));
    clear(&workbench, id, b_cx);
    assert!(!path.exists());
    assert!(tenmoku_refs(root.path()).is_empty());
}

#[gpui::test]
fn a_worktree_lane_whose_worktree_cant_be_made_ends_and_is_cleared(cx: &mut TestAppContext) {
    // A trusted folder that isn't a repository.
    let temp = dunce::canonicalize(std::env::temp_dir()).unwrap();
    let (root, state) = (
        tempfile::tempdir_in(temp).unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, made) = open_worktree_lane(&workbench, cx);
    let result = Rc::new(RefCell::new(None));
    let out = result.clone();
    workbench.update(cx, |_, cx| {
        cx.spawn(async move |_, _| *out.borrow_mut() = Some(made.await))
            .detach()
    });
    draw(cx);
    assert!(matches!(*result.borrow(), Some(Err(MadeError::Git(_)))));
    assert!(lane_of(&workbench, id, cx).is_none());
    let (next, _) = open_worktree_lane(&workbench, cx);
    assert_eq!(next.get(), 3, "its number stays spent");
}

#[gpui::test]
fn a_turn_end_while_the_worktree_is_made_freezes_it_once_made(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, made) = open_worktree_lane(&workbench, cx);
    made.detach();
    end_turn(&workbench, id, cx);
    let lane = lane_of(&workbench, id, cx).unwrap();
    assert_eq!(lane.state, LaneState::Rejected, "the turn ended");
    assert!(lane.revision.is_some());
}

#[gpui::test]
fn an_accepted_deletion_takes_the_files_buffer_and_tab_too(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let b = root.path().join("b.txt");
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let editors =
        |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| editors_of(workbench, &b, cx);
    workbench.update_in(cx, |workbench, window, cx| {
        let pane = workbench.pane().clone();
        pane.update(cx, |pane, cx| pane.open(b.clone(), window, cx));
    });
    draw(cx);
    assert_eq!(editors(&workbench, cx), [("bee\n".to_owned(), false)]);
    let mut changeset = Changeset::new("turn", origin());
    changeset.add_deleted_file(&b, "bee\n");
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_changeset(changeset, window, cx)
    });
    draw(cx);
    let decide = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| {
        workbench.update_in(cx, |workbench, window, cx| {
            workbench.decide_ai_file(&b, true, window, cx)
        });
        draw(cx);
    };

    // Open in a tab: the file and its tab go.
    decide(&workbench, cx);
    assert!(!b.exists());
    assert!(editors(&workbench, cx).is_empty());

    // Reverted: back as an unsaved buffer, which a second accept takes.
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.run_ai_changes_op(AiChangesOp::Revert, window, cx)
    });
    draw(cx);
    assert_eq!(editors(&workbench, cx), [("bee\n".to_owned(), true)]);
    decide(&workbench, cx);
    assert!(editors(&workbench, cx).is_empty());
    assert!(!b.exists());
}

/// The text of each open editor of `path`, and whether it is unsaved.
fn editors_of(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Vec<(String, bool)> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.open_editors(cx).into_iter())
            .filter(|editor| editor.read(cx).model().path() == Some(path))
            .map(|editor| {
                let buffer = editor.read(cx).model().buffer();
                (buffer.text().to_string(), buffer.is_dirty())
            })
            .collect()
    })
}

/// Shows `changeset` in the AI Changes panel and accepts its file `path`.
fn accept_turn_file(
    workbench: &Entity<Workbench>,
    changeset: Changeset,
    path: &Path,
    cx: &mut VisualTestContext,
) {
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.set_changeset(changeset, window, cx)
    });
    draw(cx);
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.decide_ai_file(path, true, window, cx)
    });
    draw(cx);
}

#[gpui::test]
fn a_deleted_file_another_lane_proposes_on_can_be_made_again(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let b = root.path().join("b.txt");
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);

    // Another lane proposes on b.txt, which no editor shows: the lanes
    // hold its buffer.
    let other = workbench.update(cx, |workbench, cx| {
        let kind = LaneKind::External { host: "acp".into() };
        let opened = workbench.open_lane(
            "Other".into(),
            AGENT.into(),
            Some("s9".into()),
            kind,
            Backing::Shared,
            cx,
        );
        opened.unwrap()
    });
    let proposed = workbench.update(cx, |workbench, cx| {
        workbench.lane_propose(
            other,
            &b,
            |snapshot| fe_buffer::ProposedChange::from_edits(snapshot, [(0..3, "BEE")], origin()),
            cx,
        )
    });
    proposed.unwrap();
    draw(cx);
    assert!(editors_of(&workbench, &b, cx).is_empty());

    // A turn deletes it, accepted: its buffer goes, the other lane's
    // proposal detached until the file is back.
    let mut deletion = Changeset::new("turn", origin());
    deletion.add_deleted_file(&b, "bee\n");
    accept_turn_file(&workbench, deletion, &b, cx);
    assert!(!b.exists());
    let detached =
        workbench.read_with(cx, |workbench, cx| workbench.lanes.read(cx).detached_keys());
    assert!(detached.contains(&b), "{detached:?}");

    // A turn making it again finds the path free.
    let mut again = Changeset::new("again", origin());
    again.add_new_file(&b, "new bee\n");
    accept_turn_file(&workbench, again, &b, cx);
    assert_eq!(
        editors_of(&workbench, &b, cx),
        [("new bee\n".to_owned(), true)]
    );
}

#[test]
fn a_locked_worktree_whose_directory_is_gone_is_not_taken_as_removed() {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let worktree = make(root.path(), state.path(), two());
    let path = worktree.refs.path.to_str().unwrap().to_owned();
    git(root.path(), &["worktree", "lock", &path]);
    fs::remove_dir_all(&worktree.refs.path).unwrap();
    let repo = Repo::discover(root.path()).unwrap().unwrap();
    assert!(LaneWorktree::clear(&worktree.refs, &repo).is_err());

    // Unlocked, it goes; once gone, clearing it again is done.
    git(root.path(), &["worktree", "unlock", &path]);
    LaneWorktree::clear(&worktree.refs, &repo).unwrap();
    LaneWorktree::clear(&worktree.refs, &repo).unwrap();
    let listed = git(root.path(), &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains(&path), "{listed}");
}
