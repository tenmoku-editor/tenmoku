//! Lane ownership and the lane record ([`super`]): two windows on one root
//! through real workbenches, the record written and read back through the
//! [`RecordWorker`], and detached work restored against the text as it is
//! now.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use fe_buffer::{Buffer, HunkStatus, Origin};
use fe_chat::{ProposeEditInput, ProposedEdit};
use fe_editor::{
    Changeset,
    lane::{Backing, Lane, LaneEvent, LaneId, LaneKind, LaneState},
    lane_project,
};
use gpui::{AnyWindowHandle, App, Entity, Task, TestAppContext, VisualTestContext, Window};

use super::{
    FileNow, LOCK, LaneOwners, LanePatch, LaneRecord, LaneStateDir, OwnedBy, PATCH, PatchChange,
    PatchFile, RECORD, RecordWorker, Refused, Taken, disk_now, read_record, record_dir, take_lock,
    write_record,
};
use crate::{
    Launch, Workbench,
    agent_tools::{self, ChatProposals},
    lanes::{LaneStore, LaneSummary, Tally, chat_lane, lanes_tests::editor_of},
    tests::{open, open_root},
};

const MAIN: &str = "func main() {\n    x := 1\n}\n";
const LIB: &str = "package main\n\nfunc a() int {\n    return 1\n}\n";
const AGENT: &str = "acp.claude-agent";

fn origin() -> Origin {
    Origin::Ai {
        agent: AGENT.into(),
        session: "s1".into(),
    }
}

/// The API chat's.
fn chat_origin() -> Origin {
    Origin::Ai {
        agent: "fastedit.chat".into(),
        session: "chat".into(),
    }
}

/// A folder holding `src/main.go` and `src/lib.go`, under the real temp
/// folder, so its path is canonical.
fn project() -> tempfile::TempDir {
    let temp = dunce::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(temp).unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/main.go"), MAIN).unwrap();
    fs::write(dir.path().join("src/lib.go"), LIB).unwrap();
    dir
}

/// Has the app keep lane records in `state`, and trusts `root`.
pub(crate) fn setup(cx: &mut TestAppContext, state: &Path, root: &Path) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        cx.set_global(LaneStateDir(Some(state.to_owned())));
        kiln_shell::trust::decide(root, true, cx);
    });
}

/// Runs the windows' work and the record worker's until neither has any.
pub(crate) fn run(cx: &mut VisualTestContext) {
    loop {
        cx.run_until_parked();
        let ran = cx.update(|_, cx| RecordWorker::of(cx).run_pending());
        if ran == 0 {
            break;
        }
    }
}

pub(crate) fn draw(cx: &mut VisualTestContext) {
    run(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    run(cx);
}

/// Whether another process would find `dir`'s lock held.
fn lock_held(dir: &Path) -> bool {
    let Ok(file) = OpenOptions::new().write(true).open(dir.join(LOCK)) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => false,
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(error)) => panic!("{error}"),
    }
}

fn store<R>(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&LaneStore) -> R,
) -> R {
    workbench.read_with(cx, |workbench, cx| f(workbench.lanes.read(cx)))
}

/// Opens an external lane for session `session`, as `lane.open` will.
fn open_lane(
    workbench: &Entity<Workbench>,
    session: &str,
    cx: &mut VisualTestContext,
) -> Result<LaneId, Refused> {
    workbench.update(cx, |workbench, cx| {
        workbench.open_lane(
            "Claude Agent".into(),
            AGENT.into(),
            Some(session.into()),
            LaneKind::External { host: "acp".into() },
            Backing::Shared,
            cx,
        )
    })
}

fn window(cx: &mut VisualTestContext) -> AnyWindowHandle {
    cx.update(|window, _| window.window_handle())
}

/// Closes the window, and lets go of the test's handle on its workbench:
/// `app` (the window's) releases it and then what it held.
pub(crate) fn close(
    workbench: Entity<Workbench>,
    cx: &mut VisualTestContext,
    app: &mut TestAppContext,
) {
    cx.update(|window, _| window.remove_window());
    drop(workbench);
    cx.run_until_parked();
    app.update(|_| {});
    app.run_until_parked();
}

fn lane(id: u32, kind: LaneKind, state: LaneState) -> Lane {
    Lane {
        id: LaneId::from_number(id).unwrap(),
        name: "Claude Agent".into(),
        agent: AGENT.into(),
        sessions: vec![format!("s{id}").into()],
        kind,
        backing: Backing::Shared,
        state,
        started: UNIX_EPOCH + Duration::from_millis(1_700_000_000_000),
        revision: None,
        pending: 0,
    }
}

fn external(id: u32, state: LaneState) -> Lane {
    lane(id, LaneKind::External { host: "acp".into() }, state)
}

/// A record of lane 1 and external lane 2, whose work is `files`.
fn record_with(files: Vec<PatchFile>) -> LaneRecord {
    let chat = LaneStore::new().lane(chat_lane()).unwrap().clone();
    let mut chat = chat;
    chat.started = UNIX_EPOCH;
    LaneRecord {
        lanes: vec![chat, external(2, LaneState::Working)],
        next: Some(3),
        patches: BTreeMap::from([(LaneId::from_number(2).unwrap(), LanePatch { files })]),
        accepted: BTreeSet::new(),
        worktrees: BTreeMap::new(),
        cleared: Vec::new(),
    }
}

fn two() -> LaneId {
    LaneId::from_number(2).unwrap()
}

/// The record in `dir`, read back as it is.
fn on_disk(dir: &Path) -> LaneRecord {
    read_record(dir).unwrap().expect("a record")
}

/// `patch` written as lane 2's into a record and read back, as a restart
/// does, whole-file operations checked against `root`'s disk.
fn round_trip(files: Vec<PatchFile>) -> Vec<PatchFile> {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path().join("record");
    write_record(&dir, &record_with(files)).unwrap();
    let mut record = on_disk(&dir);
    let Some(patch) = record.patches.get_mut(&two()) else {
        return Vec::new();
    };
    patch.recheck(disk_now);
    patch.files.clone()
}

/// `lane` proposed over `base` and detached as the record keeps it.
fn detached(base: &str, lane: &str) -> PatchChange {
    let buffer = Buffer::new(base);
    let proposal = lane_project(base, lane, buffer.current(), origin());
    PatchChange::detach(&proposal, buffer.current()).expect("the lane changes something")
}

/// Each hunk of `change` restored onto `current`: its status and old text.
fn restored(change: &PatchChange, current: &str) -> Vec<(HunkStatus, String)> {
    let buffer = Buffer::new(current);
    let proposal = change.restore(buffer.current(), origin()).unwrap();
    (proposal.hunks(buffer.current()).into_iter())
        .map(|hunk| (hunk.status, hunk.old_text.to_string()))
        .collect()
}

fn hunks_file(path: &str, change: PatchChange) -> PatchFile {
    PatchFile {
        path: PathBuf::from(path),
        change,
    }
}

// --- Two windows on one root -------------------------------------------------

#[gpui::test]
fn two_windows_on_one_root_have_one_owner_and_the_lock_passes_on_when_it_closes(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let mut c_app = cx.clone();

    // The first window takes the root's lanes, and the lock for other
    // processes.
    // A plain text file, so no language server starts.
    fs::write(root.path().join("notes.txt"), "notes\n").unwrap();
    let launch = Launch {
        root: Some(root.path().to_owned()),
        file: Some((
            root.path().join("notes.txt"),
            Some(Buffer::new("notes\n").into()),
        )),
    };
    let (a, a_cx, _) = open(cx, launch);
    draw(a_cx);
    let a_window = window(a_cx);
    let owners = a_cx.update(|_, cx| LaneOwners::of(cx));
    assert_eq!(owners.owner(root.path()), Some(Some(a_window)));
    assert!(lock_held(&dir));
    assert!(!store(&a, a_cx, LaneStore::is_local));
    let opened = open_lane(&a, "s1", a_cx).unwrap();
    assert_eq!(opened.get(), 2);
    run(a_cx);
    assert!(dir.join(RECORD).exists());

    // The second has lane 1, its chat, and is refused `lane.open`, by a
    // toast naming the owner.
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert!(store(&b, b_cx, LaneStore::is_local));
    assert_eq!(store(&b, b_cx, |store| store.lanes().len()), 1);
    assert_eq!(
        store(&b, b_cx, |store| store.label(chat_lane())),
        "lane 1 (this window)"
    );
    let refused = open_lane(&b, "s2", b_cx).unwrap_err();
    assert_eq!(refused, Refused::NotOwner(OwnedBy::Window(Some(a_window))));
    let toast = b_cx.update(|_, cx| refused.message(cx));
    assert_eq!(
        kiln_l10n::strip_isolates(&toast),
        "Another window holds this folder's agent lanes: the one showing notes.txt"
    );
    assert_eq!(owners.owner(root.path()), Some(Some(a_window)));
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 2);

    // The owner closes: the claim goes with it, and the lock once its saves
    // have run.
    close(a, a_cx, &mut app);
    assert_eq!(owners.owner(root.path()), None);
    run(b_cx);
    assert!(!lock_held(&dir));

    // The next window to open the root takes them and restores the record:
    // the agent is gone and left nothing pending, so its lane is decided.
    let (c, c_cx) = open_root(&mut c_app, root.path());
    draw(c_cx);
    let c_window = window(c_cx);
    assert_eq!(owners.owner(root.path()), Some(Some(c_window)));
    assert!(lock_held(&dir));
    assert!(!store(&c, c_cx, LaneStore::is_local));
    let restored = store(&c, c_cx, |store| store.lane(opened).cloned()).unwrap();
    assert_eq!(&*restored.agent, AGENT);
    assert_eq!(restored.sessions, vec![Arc::<str>::from("s1")]);
    assert_eq!(restored.state, LaneState::Rejected);
    assert_eq!(open_lane(&c, "s2", c_cx).unwrap().get(), 3);

    // A window already open keeps its own store.
    assert!(store(&b, b_cx, LaneStore::is_local));
    assert_eq!(
        open_lane(&b, "s3", b_cx).unwrap_err(),
        Refused::NotOwner(OwnedBy::Window(Some(c_window)))
    );
}

#[gpui::test]
fn an_untrusted_folder_keeps_its_lanes_in_memory(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        cx.set_global(LaneStateDir(Some(state.path().to_owned())));
        kiln_shell::trust::decide(root.path(), false, cx);
    });
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);

    // One owner still, but no lock file, no record, no worktree lane.
    assert!(!store(&a, a_cx, LaneStore::is_local));
    assert_eq!(open_lane(&a, "s1", a_cx).unwrap().get(), 2);
    let terminal = a.update(a_cx, |workbench, cx| {
        workbench.open_lane(
            "Terminal".into(),
            "terminal".into(),
            None,
            LaneKind::Worktree,
            Backing::Worktree,
            cx,
        )
    });
    assert_eq!(terminal, Err(Refused::Untrusted));
    run(a_cx);
    assert!(!dir.join(LOCK).exists());
    assert!(!dir.join(RECORD).exists());
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert!(store(&b, b_cx, LaneStore::is_local));

    // Trusted now: the owner takes the lock and writes its lanes.
    a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), true, cx));
    draw(a_cx);
    assert!(lock_held(&dir));
    let record = on_disk(&dir);
    assert_eq!(record.lanes.len(), 2);

    // Untrusted again: what is asked is refused, and the lock goes.
    let written = fs::read(dir.join(RECORD)).unwrap();
    a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), false, cx));
    draw(a_cx);
    assert!(!lock_held(&dir));
    open_lane(&a, "s3", a_cx).unwrap();
    run(a_cx);
    assert_eq!(fs::read(dir.join(RECORD)).unwrap(), written);
}

#[test]
fn a_save_queued_before_trust_went_is_refused() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path().join("record");
    let worker = RecordWorker::new(true);
    worker.set_trusted(&dir, Path::new("/root"), true);
    let token = worker.token(&dir, 1).unwrap();
    let taken = worker.take(token.clone(), false);
    worker.run_pending();
    assert!(matches!(
        futures::executor::block_on(taken),
        Ok(Taken::Held(None))
    ));
    worker.save(token, record_with(Vec::new()));
    // The root's trust goes, as the decisions say, though no window shows
    // it.
    worker.refresh(|_| false);
    assert_eq!(worker.run_pending(), 1);
    assert!(!dir.join(RECORD).exists());
    assert!(worker.token(&dir, 1).is_none());
}

// --- Detached hunks --------------------------------------------------------------

#[test]
fn a_restored_hunk_whose_text_the_user_edited_comes_back_stale() {
    let base = "fn a() {\n    one();\n}\n\nfn b() {\n    two();\n}\n\nfn c() {\n    three();\n}\n";
    let lane = base
        .replace("one();", "uno();")
        .replace("three();", "tres();");
    let files = round_trip(vec![hunks_file("src/a.rs", detached(base, &lane))]);
    let [file] = files.as_slice() else {
        panic!("{files:?}");
    };

    // Nothing changed meanwhile: both come back pending.
    let back = restored(&file.change, base);
    assert_eq!(
        back.iter().map(|(status, _)| *status).collect::<Vec<_>>(),
        vec![HunkStatus::Pending, HunkStatus::Pending]
    );

    // The user edited the first hunk's text: it comes back stale, the other
    // pending where it was.
    let current = base.replace("one();", "one(1);");
    let back = restored(&file.change, &current);
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].0, HunkStatus::Stale, "{back:?}");
    assert!(back[0].1.contains("one();"));
    assert_eq!(back[1].0, HunkStatus::Pending, "{back:?}");
    assert!(back[1].1.contains("three();"));

    // A stale hunk is written back stale, and stays so on a text it would
    // fit again.
    let buffer = Buffer::new(&current);
    let proposal = file.change.restore(buffer.current(), origin()).unwrap();
    let again = PatchChange::detach(&proposal, buffer.current()).unwrap();
    let files = round_trip(vec![hunks_file("src/a.rs", again)]);
    let back = restored(&files[0].change, &current);
    assert_eq!(back[0].0, HunkStatus::Stale);
    assert_eq!(back[1].0, HunkStatus::Pending);
}

#[test]
fn a_repeated_text_is_not_re_anchored() {
    // Base `x\nx\n` and current `x\n`: a hunk on either line is stale, not
    // moved onto the survivor.
    for lane in ["X\nx\n", "x\nX\n"] {
        let files = round_trip(vec![hunks_file("src/x.txt", detached("x\nx\n", lane))]);
        let back = restored(&files[0].change, "x\n");
        assert_eq!(back.len(), 1, "{lane:?}: {back:?}");
        assert_eq!(back[0].0, HunkStatus::Stale, "{lane:?}: {back:?}");
    }

    // Repeated text with the same neighbours is never unique: stale once
    // anything changed, however far off.
    let base = "a\nx\nb\na\nx\nb\nend\n";
    let lane = "a\nX\nb\na\nx\nb\nend\n";
    let files = round_trip(vec![hunks_file("src/r.txt", detached(base, lane))]);
    assert_eq!(restored(&files[0].change, base)[0].0, HunkStatus::Pending);
    let back = restored(&files[0].change, "a\nx\nb\na\nx\nb\nthe end\n");
    assert_eq!(back[0].0, HunkStatus::Stale, "{back:?}");

    // Nor is the text the user moved: its hunk is stale, not found again.
    let base = "one\ntwo\nthree\nfour\nfive\n";
    let lane = "one\ntwo\nTHREE\nfour\nfive\n";
    let files = round_trip(vec![hunks_file("src/m.txt", detached(base, lane))]);
    let back = restored(&files[0].change, "two\nthree\nfour\nfive\none\n");
    assert_eq!(back[0].0, HunkStatus::Stale, "{back:?}");
}

// --- Whole-file operations ----------------------------------------------------

#[gpui::test]
fn a_pending_new_file_and_a_pending_deletion_survive_a_restart(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    let lib = root.path().join("src/lib.go");
    let new = root.path().join("src/new.go");
    // A record left by an earlier session: lane 2's deletion of lib.go.
    let deletion = PatchFile {
        path: lib.clone(),
        change: PatchChange::Deleted {
            expected: LIB.to_owned(),
            stale: false,
        },
    };
    write_record(&dir, &record_with(vec![deletion.clone()])).unwrap();
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();

    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let two = LaneId::from_number(2).unwrap();
    assert_eq!(
        store(&a, a_cx, |store| store.detached(two).to_vec()),
        vec![deletion.clone()]
    );
    let lane = store(&a, a_cx, |store| store.lane(two).cloned()).unwrap();
    assert_eq!((lane.state, lane.pending), (LaneState::Abandoned, 1));

    // Lane 2 proposes a new file in a turn, which the record keeps beside
    // the deletion.
    a_cx.update(|window, cx| {
        a.update(cx, |workbench, cx| {
            let mut changeset = Changeset::new("turn-2", origin());
            changeset.add_new_file(new.clone(), "package main\n");
            LaneStore::set_changeset(workbench, two, changeset, None, window, cx);
        })
    });
    draw(a_cx);
    let record = on_disk(&dir);
    let files = &record.patches[&two].files;
    assert_eq!(files.len(), 2, "{files:?}");

    // A restart: both come back pending, the lane with them.
    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    let mut detached = store(&b, b_cx, |store| store.detached(two).to_vec());
    detached.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        detached,
        vec![
            deletion,
            PatchFile {
                path: new,
                change: PatchChange::New {
                    text: "package main\n".to_owned(),
                    stale: false,
                },
            },
        ]
    );
    let lane = store(&b, b_cx, |store| store.lane(two).cloned()).unwrap();
    assert_eq!((lane.state, lane.pending), (LaneState::Abandoned, 2));
    let summary = store(&b, b_cx, |store| store.summaries())
        .into_iter()
        .find(|summary| summary.id == two)
        .unwrap();
    assert_eq!(summary.conflicts, 0);
}

#[test]
fn each_whole_file_operation_comes_back_stale_when_its_precondition_broke() {
    let root = project();
    let path = |name: &str| root.path().join(name);
    let op = |name: &str, change: PatchChange| PatchFile {
        path: path(name),
        change,
    };
    let saved = vec![
        op(
            "src/new.go",
            PatchChange::New {
                text: "package main\n".to_owned(),
                stale: false,
            },
        ),
        op(
            "src/lib.go",
            PatchChange::Deleted {
                expected: LIB.to_owned(),
                stale: false,
            },
        ),
        op(
            "src/main.go",
            PatchChange::Deleted {
                expected: MAIN.to_owned(),
                stale: false,
            },
        ),
        op(
            "src/kept.go",
            PatchChange::New {
                text: "package kept\n".to_owned(),
                stale: true,
            },
        ),
    ];
    // Unchanged meanwhile, each holds.
    assert_eq!(round_trip(saved.clone()), saved);

    // Meanwhile the user made new.go (add/add), edited lib.go
    // (delete/modify) and deleted main.go already.
    fs::write(path("src/new.go"), "package user\n").unwrap();
    fs::write(path("src/lib.go"), LIB.replace("return 1", "return 7")).unwrap();
    fs::remove_file(path("src/main.go")).unwrap();
    let back = round_trip(saved);
    assert_eq!(
        back,
        vec![
            op(
                "src/new.go",
                PatchChange::New {
                    text: "package main\n".to_owned(),
                    stale: true,
                },
            ),
            op(
                "src/lib.go",
                PatchChange::Deleted {
                    expected: LIB.to_owned(),
                    stale: true,
                },
            ),
            // The deletion already done stays as it was: accepting it
            // changes nothing and decides it.
            op(
                "src/main.go",
                PatchChange::Deleted {
                    expected: MAIN.to_owned(),
                    stale: false,
                },
            ),
            // The one saved stale stays stale though its path is free.
            op(
                "src/kept.go",
                PatchChange::New {
                    text: "package kept\n".to_owned(),
                    stale: true,
                },
            ),
        ]
    );

    // Counted as undecided, stale ones too, until rejected.
    let store = LaneStore::from_record(record_with(back));
    let two = store.lane(LaneId::from_number(2).unwrap()).unwrap();
    assert_eq!((two.state, two.pending), (LaneState::Abandoned, 4));
}

#[test]
fn the_record_keeps_every_lane_and_the_next_number() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path().join("record");
    let mut record = record_with(vec![hunks_file("src/a.rs", detached("a\nb\n", "a\nB\n"))]);
    let mut worktree = lane(4, LaneKind::Worktree, LaneState::PendingReview);
    worktree.backing = Backing::Worktree;
    worktree.revision = Some(fe_editor::lane::TreeId("abc123".into()));
    record.lanes.push(worktree);
    record.next = Some(9);
    write_record(&dir, &record).unwrap();
    record.accepted.insert(two());
    write_record(&dir, &record).unwrap();
    assert_eq!(read_record(&dir).unwrap(), Some(record.clone()));

    // A lane without work any more has no patch file left.
    record.patches.clear();
    write_record(&dir, &record).unwrap();
    assert!(!dir.join(format!("2{PATCH}")).exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::File::open(dir.join(RECORD))
            .unwrap()
            .metadata()
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

// --- Handing the lanes on, and leaving a root ---------------------------------

/// Switches `workbench`'s root to `root`, as Open Folder does.
pub(crate) fn set_root(workbench: &Entity<Workbench>, root: &Path, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(root.to_owned(), window, cx)
        })
    });
}

#[gpui::test]
fn leaving_a_root_writes_its_record_and_starts_the_next_ones_lanes_afresh(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let (first, second, third) = (project(), project(), project());
    setup(cx, state.path(), first.path());
    cx.update(|cx| {
        kiln_shell::trust::decide(second.path(), true, cx);
        kiln_shell::trust::decide(third.path(), true, cx);
    });
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, first.path());
    draw(a_cx);
    open_lane(&a, "s1", a_cx).unwrap();
    draw(a_cx);

    // Owner to owner: the first root's record keeps lane 2; the second
    // root's lanes are lane 1 alone.
    set_root(&a, second.path(), a_cx);
    draw(a_cx);
    let first_dir = record_dir(state.path(), first.path());
    assert_eq!(on_disk(&first_dir).lanes.len(), 2);
    assert!(!lock_held(&first_dir));
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 1);
    assert!(!store(&a, a_cx, LaneStore::is_local));
    let second_dir = record_dir(state.path(), second.path());
    assert!(lock_held(&second_dir));
    assert_eq!(on_disk(&second_dir).lanes.len(), 1);

    // Owner to another window's root: the window's own store, lane 1 alone.
    let (b, b_cx) = open_root(&mut b_app, third.path());
    draw(b_cx);
    open_lane(&b, "s9", b_cx).unwrap();
    open_lane(&a, "s2", a_cx).unwrap();
    set_root(&a, third.path(), a_cx);
    draw(a_cx);
    assert!(store(&a, a_cx, LaneStore::is_local));
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 1);
    assert_eq!(on_disk(&second_dir).lanes.len(), 2);
    assert!(!lock_held(&second_dir));
    assert_eq!(
        on_disk(&record_dir(state.path(), third.path())).lanes.len(),
        2
    );
}

#[gpui::test]
fn close_folder_gives_back_the_roots_lock_and_another_window_restores_its_lanes(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    setup(cx, state.path(), root.path());
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let opened = open_lane(&a, "s1", a_cx).unwrap();
    draw(a_cx);
    assert!(lock_held(&dir));

    // Close Folder: the owner's claim, lock and store go, its last save
    // written first.
    a_cx.update(|window, cx| a.update(cx, |workbench, cx| workbench.close_root(window, cx)));
    draw(a_cx);
    let owners = a_cx.update(|_, cx| LaneOwners::of(cx));
    assert_eq!(owners.owner(root.path()), None);
    assert!(!lock_held(&dir));
    assert_eq!(on_disk(&dir).lanes.len(), 2);

    // Another window takes the folder's lanes and restores them.
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert!(!store(&b, b_cx, LaneStore::is_local));
    assert!(lock_held(&dir));
    assert!(store(&b, b_cx, |store| store.lane(opened).is_some()));

    // The closed window's later saves leave the record alone.
    open_lane(&a, "s2", a_cx).unwrap();
    draw(a_cx);
    assert_eq!(on_disk(&dir).lanes.len(), 2);
}

#[gpui::test]
fn a_save_queued_when_the_owner_closes_runs_before_the_lock_is_given_back(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let worker = a_cx.update(|_, cx| RecordWorker::of(cx));
    open_lane(&a, "s1", a_cx).unwrap();
    close(a, a_cx, &mut app);

    // Another process still finds the lock held while the save waits.
    assert!(lock_held(&dir));
    assert_eq!(on_disk(&dir).lanes.len(), 1);
    worker.run_pending();
    assert_eq!(on_disk(&dir).lanes.len(), 2);
    assert!(!lock_held(&dir));
}

#[gpui::test]
fn a_root_left_and_then_untrusted_takes_no_queued_save(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let (first, second) = (project(), project());
    setup(cx, state.path(), first.path());
    cx.update(|cx| kiln_shell::trust::decide(second.path(), true, cx));
    let (a, a_cx) = open_root(cx, first.path());
    draw(a_cx);
    let dir = record_dir(state.path(), first.path());
    assert_eq!(on_disk(&dir).lanes.len(), 1);

    // A save queued, the root left (another queued), then its trust
    // revoked before the worker gets to them.
    open_lane(&a, "s1", a_cx).unwrap();
    set_root(&a, second.path(), a_cx);
    a_cx.run_until_parked();
    a_cx.update(|_, cx| kiln_shell::trust::decide(first.path(), false, cx));
    draw(a_cx);
    assert_eq!(on_disk(&dir).lanes.len(), 1);
}

#[gpui::test]
fn trusting_a_folder_again_restores_nothing_twice(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    let new = PatchFile {
        path: root.path().join("src/new.go"),
        change: PatchChange::New {
            text: "package main\n".to_owned(),
            stale: false,
        },
    };
    write_record(&dir, &record_with(vec![new.clone()])).unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 2);
    for trusted in [false, true, false, true] {
        a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), trusted, cx));
        draw(a_cx);
    }
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 2);
    assert_eq!(
        store(&a, a_cx, |store| store.detached(two()).to_vec()),
        vec![new]
    );
    // The lock went with trust, and isn't taken again until the folder is
    // opened again: nothing is written meanwhile, and no lane opens.
    let record = on_disk(&dir);
    assert_eq!(record.lanes.len(), 2);
    assert_eq!(record.patches[&two()].files.len(), 1);
    assert!(!lock_held(&dir));
    assert_eq!(open_lane(&a, "s9", a_cx), Err(Refused::Reopen));
}

#[gpui::test]
fn trust_given_while_another_process_holds_the_lock_keeps_the_windows_own_store(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    let other = take_lock(&dir).unwrap().expect("free");
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        cx.set_global(LaneStateDir(Some(state.path().to_owned())));
        kiln_shell::trust::decide(root.path(), false, cx);
    });
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    assert!(!store(&a, a_cx, LaneStore::is_local));
    // Opened while untrusted, in memory.
    open_lane(&a, "s0", a_cx).unwrap();

    a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), true, cx));
    draw(a_cx);
    assert!(store(&a, a_cx, LaneStore::is_local));
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 1);
    assert_eq!(
        open_lane(&a, "s1", a_cx),
        Err(Refused::NotOwner(OwnedBy::Process))
    );
    let owners = a_cx.update(|_, cx| LaneOwners::of(cx));
    assert_eq!(owners.owner(root.path()), None);
    assert!(!dir.join(RECORD).exists());
    drop(other);
}

#[gpui::test]
fn no_lane_opens_before_the_lock_is_held_and_lanes_opened_untrusted_keep_their_numbers(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    let new = PatchFile {
        path: root.path().join("src/new.go"),
        change: PatchChange::New {
            text: "package main\n".to_owned(),
            stale: false,
        },
    };
    write_record(&dir, &record_with(vec![new.clone()])).unwrap();
    setup(cx, state.path(), root.path());
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    // The worker hasn't taken the lock yet: another process may hold it.
    a_cx.run_until_parked();
    assert_eq!(open_lane(&a, "early", a_cx), Err(Refused::Pending));
    draw(a_cx);
    assert_eq!(open_lane(&a, "later", a_cx).unwrap().get(), 3);

    // A lane opened while the folder wasn't trusted keeps its number when
    // trust comes and the record is read; the saved lane it took the
    // number of is numbered after.
    let other = project();
    let other_dir = record_dir(state.path(), other.path());
    write_record(&other_dir, &record_with(vec![new.clone()])).unwrap();
    b_app.update(|cx| kiln_shell::trust::decide(other.path(), false, cx));
    let (b, b_cx) = open_root(&mut b_app, other.path());
    draw(b_cx);
    assert_eq!(open_lane(&b, "live", b_cx).unwrap(), two());
    b_cx.update(|_, cx| kiln_shell::trust::decide(other.path(), true, cx));
    draw(b_cx);
    let live = store(&b, b_cx, |store| store.lane(two()).cloned()).unwrap();
    assert_eq!(live.sessions, vec![Arc::<str>::from("live")]);
    assert_eq!(live.state, LaneState::Working);
    assert!(store(&b, b_cx, |store| store.detached(two()).is_empty()));
    let three = LaneId::from_number(3).unwrap();
    let saved = store(&b, b_cx, |store| store.lane(three).cloned()).unwrap();
    assert_eq!(saved.sessions, vec![Arc::<str>::from("s2")]);
    assert_eq!(
        store(&b, b_cx, |store| store.detached(three).to_vec()),
        vec![new]
    );
    assert_eq!(on_disk(&other_dir).lanes.len(), 3);
}

#[test]
fn a_record_whose_lanes_cant_all_be_numbered_is_kept_as_it_is() {
    let mut store = LaneStore::new();
    let opened = store
        .open_lane(
            "Here".into(),
            AGENT.into(),
            Some("here".into()),
            LaneKind::External { host: "acp".into() },
            Backing::Shared,
            UNIX_EPOCH,
        )
        .unwrap();
    assert_eq!(opened, two());
    let pending = PatchFile {
        path: PathBuf::from("/nowhere/new.go"),
        change: PatchChange::New {
            text: "package main\n".to_owned(),
            stale: false,
        },
    };
    let mut record = record_with(vec![pending]);
    record.next = None;
    assert!(!store.adopt_record(record));
    assert_eq!(store.lanes().len(), 2);
    let lane = store.lane(two()).unwrap();
    assert_eq!(&*lane.name, "Here");
    assert!(store.detached(two()).is_empty());
}

// --- Whole-file operations against open buffers and unreadable files ---------

#[gpui::test]
fn unsaved_edits_in_an_open_buffer_break_a_restored_operation(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let (first, second) = (project(), project());
    fs::write(first.path().join("notes.txt"), "notes\n").unwrap();
    setup(cx, state.path(), first.path());
    cx.update(|cx| kiln_shell::trust::decide(second.path(), true, cx));
    let mut b_app = cx.clone();

    // Delete/modify: the disk still has the text the deletion expects, the
    // open buffer doesn't.
    let deletion = PatchFile {
        path: first.path().join("notes.txt"),
        change: PatchChange::Deleted {
            expected: "notes\n".to_owned(),
            stale: false,
        },
    };
    let dir = record_dir(state.path(), first.path());
    write_record(&dir, &record_with(vec![deletion.clone()])).unwrap();
    let launch = Launch {
        root: Some(first.path().to_owned()),
        file: Some((
            first.path().join("notes.txt"),
            Some(Buffer::new("notes, edited\n").into()),
        )),
    };
    let (a, a_cx, _) = open(cx, launch);
    draw(a_cx);
    let PatchChange::Deleted { stale, .. } =
        store(&a, a_cx, |store| store.detached(two()).to_vec())[0].change
    else {
        panic!("a deletion");
    };
    assert!(stale);

    // Add/add: no file on disk, but an unsaved buffer for the path.
    let addition = PatchFile {
        path: second.path().join("draft.txt"),
        change: PatchChange::New {
            text: "lane\n".to_owned(),
            stale: false,
        },
    };
    let dir = record_dir(state.path(), second.path());
    write_record(&dir, &record_with(vec![addition])).unwrap();
    let launch = Launch {
        root: Some(second.path().to_owned()),
        file: Some((
            second.path().join("draft.txt"),
            Some(Buffer::new("mine\n").into()),
        )),
    };
    let (b, b_cx, _) = open(&mut b_app, launch);
    draw(b_cx);
    let detached = store(&b, b_cx, |store| store.detached(two()).to_vec());
    assert!(
        matches!(detached[0].change, PatchChange::New { stale: true, .. }),
        "{detached:?}"
    );
}

#[test]
fn an_unreadable_file_breaks_every_precondition_and_drops_nothing() {
    let root = project();
    let folder = root.path().join("src");
    let binary = root.path().join("binary");
    fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(disk_now(&folder), FileNow::Unknown);
    assert_eq!(disk_now(&binary), FileNow::Unknown);
    let deleted = |path: &Path| PatchFile {
        path: path.to_owned(),
        change: PatchChange::Deleted {
            expected: "\u{fffd}".to_owned(),
            stale: false,
        },
    };
    let new = PatchFile {
        path: folder.clone(),
        change: PatchChange::New {
            text: "x\n".to_owned(),
            stale: false,
        },
    };
    let back = round_trip(vec![deleted(&folder), deleted(&binary), new]);
    assert_eq!(back.len(), 3);
    assert!(
        back.iter().all(|file| file.change.counts().stale == 1),
        "{back:?}"
    );
}

#[test]
fn deciding_the_rest_of_a_partly_accepted_lane_after_a_restart_accepts_it() {
    let pending = || PatchFile {
        path: PathBuf::from("/nowhere/new.go"),
        change: PatchChange::New {
            text: "package main\n".to_owned(),
            stale: false,
        },
    };
    let mut record = record_with(vec![pending()]);
    record.lanes[1].state = LaneState::PendingReview;
    record.accepted.insert(two());
    let state = tempfile::tempdir().unwrap();
    write_record(state.path(), &record).unwrap();
    let mut store = LaneStore::from_record(on_disk(state.path()));
    assert_eq!(store.lane(two()).unwrap().state, LaneState::Abandoned);
    store.recount(two(), Tally::default());
    assert_eq!(store.lane(two()).unwrap().state, LaneState::Accepted);

    // One that never accepted anything is Rejected.
    let mut store = LaneStore::from_record(record_with(vec![pending()]));
    store.recount(two(), Tally::default());
    assert_eq!(store.lane(two()).unwrap().state, LaneState::Rejected);
}

// --- A record that can't be read -----------------------------------------------

#[gpui::test]
fn a_record_that_cant_be_read_is_never_written_over_and_is_read_again(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    fs::create_dir_all(&dir).unwrap();
    let newer = br#"{"version": 99, "next": 5, "lanes": []}"#;
    fs::write(dir.join(RECORD), newer).unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    assert_eq!(open_lane(&a, "s7", a_cx).unwrap(), two());
    draw(a_cx);
    assert_eq!(fs::read(dir.join(RECORD)).unwrap(), newer);

    // Readable again: the next change reads it and writes the lanes back,
    // the one opened meanwhile keeping its number.
    write_record(&dir, &record_with(Vec::new())).unwrap();
    open_lane(&a, "s8", a_cx).unwrap();
    draw(a_cx);
    let record = on_disk(&dir);
    assert_eq!(record.lanes.len(), 4, "{:?}", record.lanes);
    let live = store(&a, a_cx, |store| store.lane(two()).cloned()).unwrap();
    assert_eq!(live.sessions, vec![Arc::<str>::from("s7")]);
}

#[gpui::test]
fn a_patch_that_cant_be_read_is_kept(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    write_record(&dir, &record_with(Vec::new())).unwrap();
    let patch = dir.join(format!("2{PATCH}"));
    fs::write(&patch, b"{ not json").unwrap();
    let record = fs::read(dir.join(RECORD)).unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    open_lane(&a, "s7", a_cx).unwrap();
    draw(a_cx);
    assert_eq!(fs::read(&patch).unwrap(), b"{ not json");
    assert_eq!(fs::read(dir.join(RECORD)).unwrap(), record);
}

// --- Replies, trust cycles and late buffers ---------------------------------

#[gpui::test]
fn a_reply_for_a_root_left_before_it_came_is_dropped(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let roots: Vec<_> = (0..6).map(|_| project()).collect();
    let dir = |i: usize| record_dir(state.path(), roots[i].path());
    setup(cx, state.path(), roots[0].path());
    cx.update(|cx| {
        for root in &roots {
            kiln_shell::trust::decide(root.path(), true, cx);
        }
    });
    // Root 0 has a record of two lanes; root 2's lock is another
    // process's; root 4's record can't be read.
    write_record(&dir(0), &record_with(Vec::new())).unwrap();
    let other = take_lock(&dir(2)).unwrap().expect("free");
    fs::create_dir_all(dir(4)).unwrap();
    fs::write(dir(4).join(RECORD), b"{ not json").unwrap();

    let (a, a_cx) = open_root(cx, roots[0].path());
    for (from, to) in [(0, 1), (2, 3), (4, 5)] {
        if from > 0 {
            set_root(&a, roots[from].path(), a_cx);
        }
        // Left before the worker answers for it.
        a_cx.run_until_parked();
        set_root(&a, roots[to].path(), a_cx);
        draw(a_cx);
        assert!(!store(&a, a_cx, LaneStore::is_local), "{to}");
        assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 1, "{to}");
        assert!(lock_held(&dir(to)), "{to}");
        assert_eq!(on_disk(&dir(to)).lanes.len(), 1, "{to}");
        assert_eq!(open_lane(&a, &format!("s{to}"), a_cx).unwrap(), two());
        draw(a_cx);
        assert_eq!(on_disk(&dir(to)).lanes.len(), 2, "{to}");
    }
    assert_eq!(on_disk(&dir(0)).lanes.len(), 2);
    assert_eq!(fs::read(dir(4).join(RECORD)).unwrap(), b"{ not json");
    drop(other);
}

#[gpui::test]
fn trust_coming_back_writes_nothing_over_another_owners_record(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    open_lane(&a, "s1", a_cx).unwrap();
    draw(a_cx);
    a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), false, cx));
    draw(a_cx);
    assert!(!lock_held(&dir));

    // Another process takes the lock and changes the record: lane 2's
    // session and work, a lane cleared, a lane added; then lets go.
    let lock = take_lock(&dir).unwrap().expect("free");
    let mut theirs = on_disk(&dir);
    let three = LaneId::from_number(3).unwrap();
    theirs.lanes[1].sessions = vec!["theirs".into()];
    theirs.lanes.push(external(3, LaneState::Working));
    theirs.next = Some(4);
    let new = |name: &str| PatchFile {
        path: root.path().join(name),
        change: PatchChange::New {
            text: "package theirs\n".to_owned(),
            stale: false,
        },
    };
    theirs.patches.insert(
        two(),
        LanePatch {
            files: vec![new("src/two.go")],
        },
    );
    theirs.patches.insert(
        three,
        LanePatch {
            files: vec![new("src/three.go")],
        },
    );
    theirs.accepted.insert(two());
    write_record(&dir, &theirs).unwrap();
    drop(lock);
    let written = fs::read(dir.join(RECORD)).unwrap();

    // Trust comes back: this window writes nothing over it, and opens no
    // lane, until the folder is opened again.
    a_cx.update(|_, cx| kiln_shell::trust::decide(root.path(), true, cx));
    draw(a_cx);
    open_lane(&a, "s2", a_cx).unwrap_err();
    a.update(a_cx, |workbench, cx| workbench.sync_lanes(cx));
    draw(a_cx);
    assert_eq!(fs::read(dir.join(RECORD)).unwrap(), written);
    assert!(dir.join(format!("2{PATCH}")).exists());
    assert!(dir.join(format!("3{PATCH}")).exists());
    assert!(!lock_held(&dir));

    // Opened again, the folder's lanes are the other owner's.
    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert_eq!(store(&b, b_cx, |store| store.lanes().len()), 3);
    let two_now = store(&b, b_cx, |store| store.lane(two()).cloned()).unwrap();
    assert_eq!(two_now.sessions, vec![Arc::<str>::from("theirs")]);
    assert_eq!(
        store(&b, b_cx, |store| store.detached(three).to_vec()),
        vec![new("src/three.go")]
    );
}

#[gpui::test]
fn no_lane_opens_while_the_lock_cant_be_taken(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    // A file where the records' folder goes: the lock can't be made.
    fs::write(state.path().join("lanes"), b"").unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    assert!(!store(&a, a_cx, LaneStore::is_local));
    assert_eq!(open_lane(&a, "s1", a_cx), Err(Refused::Pending));
    let terminal = a.update(a_cx, |workbench, cx| {
        workbench.open_lane(
            "Terminal".into(),
            "terminal".into(),
            None,
            LaneKind::Worktree,
            Backing::Worktree,
            cx,
        )
    });
    assert_eq!(terminal, Err(Refused::Pending));

    // Once it can be, the next change takes it.
    fs::remove_file(state.path().join("lanes")).unwrap();
    a.update(a_cx, |workbench, cx| workbench.save_lanes(cx));
    draw(a_cx);
    assert!(lock_held(&dir));
    assert_eq!(open_lane(&a, "s1", a_cx).unwrap(), two());
    draw(a_cx);
    assert_eq!(on_disk(&dir).lanes.len(), 2);
}

#[gpui::test]
fn a_cleared_lane_stays_cleared_when_the_folder_is_opened_again(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    // Lane 2 decided; lane 3 Abandoned with restored work.
    let mut record = record_with(Vec::new());
    record.lanes[1].state = LaneState::Rejected;
    let three = LaneId::from_number(3).unwrap();
    record.lanes.push(external(3, LaneState::Working));
    record.next = Some(4);
    let pending = PatchFile {
        path: root.path().join("src/new.go"),
        change: PatchChange::New {
            text: "package main\n".to_owned(),
            stale: false,
        },
    };
    record.patches.clear();
    record.patches.insert(
        three,
        LanePatch {
            files: vec![pending],
        },
    );
    write_record(&dir, &record).unwrap();
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    assert_eq!(
        store(&a, a_cx, |store| store.lane(three).unwrap().state),
        LaneState::Abandoned
    );

    a.update(a_cx, |workbench, cx| {
        workbench.clear_lane(two(), false, cx);
        workbench.clear_lane(three, true, cx);
    });
    draw(a_cx);
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 1);
    assert_eq!(on_disk(&dir).lanes.len(), 1);
    assert!(!dir.join(format!("3{PATCH}")).exists());

    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    assert_eq!(store(&b, b_cx, |store| store.lanes().len()), 1);
    assert!(store(&b, b_cx, |store| store.detached(three).is_empty()));
    // Numbers stay spent.
    assert_eq!(open_lane(&b, "s4", b_cx).unwrap().get(), 4);
}

#[gpui::test]
fn a_buffer_that_comes_after_the_record_still_breaks_a_deletion(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = project();
    let dir = record_dir(state.path(), root.path());
    let notes = root.path().join("notes.txt");
    // A deletion whose file is gone from disk as the record is read.
    let deletion = PatchFile {
        path: notes.clone(),
        change: PatchChange::Deleted {
            expected: "notes\n".to_owned(),
            stale: false,
        },
    };
    write_record(&dir, &record_with(vec![deletion.clone()])).unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    assert_eq!(
        store(&a, a_cx, |store| store.detached(two()).to_vec()),
        vec![deletion]
    );

    // Its buffer comes later, with other text (a backup restored after
    // the record was read).
    fs::write(&notes, "notes, edited\n").unwrap();
    let pane = a.read_with(a_cx, |workbench, _| workbench.pane().clone());
    a_cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(notes.clone(), window, cx)));
    draw(a_cx);
    a.update(a_cx, |workbench, cx| workbench.sync_lanes(cx));
    draw(a_cx);
    let detached = store(&a, a_cx, |store| store.detached(two()).to_vec());
    assert!(
        matches!(detached[0].change, PatchChange::Deleted { stale: true, .. }),
        "{detached:?}"
    );
    let record = on_disk(&dir);
    assert!(matches!(
        record.patches[&two()].files[0].change,
        PatchChange::Deleted { stale: true, .. }
    ));
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_is_there() {
    let root = project();
    let link = root.path().join("dangling");
    std::os::unix::fs::symlink(root.path().join("nowhere"), &link).unwrap();
    assert_eq!(disk_now(&link), FileNow::Unknown);
    assert_eq!(disk_now(&root.path().join("absent")), FileNow::Absent);
    let new = PatchChange::New {
        text: "x\n".to_owned(),
        stale: false,
    };
    let deleted = PatchChange::Deleted {
        expected: "x\n".to_owned(),
        stale: false,
    };
    for change in [new, deleted] {
        let back = change.rechecked(&disk_now(&link));
        assert_eq!(back.counts().stale, 1, "{back:?}");
    }
}

#[gpui::test]
fn a_root_left_before_the_worker_answered_keeps_lane_1s_pending_work(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let (first, second) = (project(), project());
    let (first_dir, second_dir) = (
        record_dir(state.path(), first.path()),
        record_dir(state.path(), second.path()),
    );
    let lib = first.path().join("src/lib.go");
    let new = first.path().join("src/new.go");
    let deletion = PatchFile {
        path: lib,
        change: PatchChange::Deleted {
            expected: LIB.to_owned(),
            stale: false,
        },
    };
    write_record(&first_dir, &record_with(vec![deletion.clone()])).unwrap();
    setup(cx, state.path(), first.path());
    cx.update(|cx| kiln_shell::trust::decide(second.path(), true, cx));

    // The worker hasn't answered for the first root when lane 1 gets a
    // proposal and the window moves on.
    let (a, a_cx) = open_root(cx, first.path());
    a_cx.run_until_parked();
    let chat = chat_lane();
    a_cx.update(|window, cx| {
        a.update(cx, |workbench, cx| {
            let mut changeset = Changeset::new("turn-1", origin());
            changeset.add_new_file(new.clone(), "package main\n");
            LaneStore::set_changeset(workbench, chat, changeset, None, window, cx);
        })
    });
    set_root(&a, second.path(), a_cx);
    draw(a_cx);

    // Its record has the work beside what it already held.
    let record = on_disk(&first_dir);
    assert_eq!(record.lanes.len(), 2);
    assert_eq!(
        record.patches[&chat].files,
        vec![PatchFile {
            path: new,
            change: PatchChange::New {
                text: "package main\n".to_owned(),
                stale: false,
            },
        }]
    );
    assert_eq!(record.patches[&two()].files, vec![deletion]);
    assert!(!lock_held(&first_dir));
    assert!(lock_held(&second_dir));
    assert_eq!(store(&a, a_cx, |store| store.lanes().len()), 1);
}

// --- The API chat's own work --------------------------------------------------

/// Opens the window's chat, and gives its proposals, as its tool loop
/// keeps them and gave them to lane 1.
fn chat_proposals(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<ChatProposals>> {
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.open_chat(window, cx)));
    draw(cx);
    store(workbench, cx, LaneStore::chat_proposals).expect("the chat's")
}

/// Runs `start`'s task, one of the chat's tools, to its end.
fn finish<T: 'static>(
    cx: &mut VisualTestContext,
    start: impl FnOnce(&mut Window, &mut App) -> Task<T>,
) -> T {
    let slot: Rc<RefCell<Option<T>>> = Rc::default();
    cx.update(|window, cx| {
        let task = start(window, cx);
        let slot = slot.clone();
        cx.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
            .detach();
    });
    draw(cx);
    slot.borrow_mut().take().expect("the tool finished")
}

/// The chat's `propose_edit` of `old_text` to `new_text` in `path`, in
/// the turn running.
fn chat_propose(
    workbench: &Entity<Workbench>,
    proposals: &Rc<RefCell<ChatProposals>>,
    path: &str,
    (old_text, new_text): (&str, &str),
    cx: &mut VisualTestContext,
) {
    let input = ProposeEditInput {
        path: path.to_owned(),
        edits: vec![ProposedEdit {
            old_text: old_text.to_owned(),
            new_text: new_text.to_owned(),
        }],
    };
    let proposed = finish(cx, |window, cx| {
        agent_tools::propose_edit(workbench, proposals, input, window, cx)
    });
    proposed.expect("proposed");
}

/// A folder of `notes.txt` and `other.txt`, text files only, so no
/// language server starts once it's trusted.
fn text_project() -> tempfile::TempDir {
    let temp = dunce::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(temp).unwrap();
    fs::write(dir.path().join("notes.txt"), "one\ntwo\n").unwrap();
    fs::write(dir.path().join("other.txt"), "other\n").unwrap();
    dir
}

fn chat_pending(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    store(workbench, cx, |store| {
        store.lane(chat_lane()).unwrap().pending
    })
}

/// Lane 1's restored work, by path.
fn chat_detached(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<PatchFile> {
    let mut files = store(workbench, cx, |store| store.detached(chat_lane()).to_vec());
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// `notes.txt`'s restored hunks, over its text: `two` made `TWO`, pending.
fn assert_notes_restored(file: &PatchFile, root: &Path) {
    assert_notes_made(file, root, "TWO\n");
}

/// `notes.txt`'s restored hunks, over its text: `two` made `made`, pending.
fn assert_notes_made(file: &PatchFile, root: &Path, made: &str) {
    assert_eq!(file.path, root.join("notes.txt"));
    let buffer = Buffer::new("one\ntwo\n");
    let proposal = file.change.restore(buffer.current(), origin()).unwrap();
    let hunks: Vec<(HunkStatus, String, String)> = (proposal.hunks(buffer.current()).into_iter())
        .map(|hunk| {
            (
                hunk.status,
                hunk.old_text.to_string(),
                hunk.new_text.to_string(),
            )
        })
        .collect();
    assert_eq!(
        hunks,
        vec![(HunkStatus::Pending, "two\n".to_owned(), made.to_owned())]
    );
}

/// Ends the chat's turn and hands its changeset to the workbench, as the
/// loop does.
fn hand_in(
    workbench: &Entity<Workbench>,
    proposals: &Rc<RefCell<ChatProposals>>,
    cx: &mut VisualTestContext,
) {
    let handed_in = finish(cx, |window, cx| {
        agent_tools::end_turn(workbench, proposals, window, cx)
    });
    assert!(handed_in);
}

/// The turn the AI Changes panel shows, by id.
fn shown_turn(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<String> {
    workbench.read_with(cx, |workbench, _| {
        (workbench.ai_changes.as_ref()).map(|state| state.changeset.turn_id().to_owned())
    })
}

/// A refactor preview of an edit to `other.txt`, under `root`, takes the AI
/// Changes panel, asked for in `notes.txt`'s editor.
fn preview(workbench: &Entity<Workbench>, root: &Path, cx: &mut VisualTestContext) {
    let source = editor_of(workbench, &root.join("notes.txt"), cx)
        .read_with(cx, |editor, _| editor.model().buffer().id());
    let edit = lsp_types::TextEdit {
        range: lsp_types::Range::default(),
        new_text: "// c\n".into(),
    };
    let edits = vec![fe_lsp::FileEdits::closed(
        root.join("other.txt"),
        vec![edit],
        fe_lsp::PositionEncoding::Utf16,
    )];
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.preview_file_edits("Rename", source, edits, window, cx)
        })
    })
    .expect("previewed");
    draw(cx);
    assert_eq!(shown_turn(workbench, cx).as_deref(), Some("Rename"));
}

/// Lane 1 as the panels list it.
fn chat_summary(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> LaneSummary {
    (store(workbench, cx, LaneStore::summaries).into_iter())
        .find(|summary| summary.id == chat_lane())
        .unwrap()
}

/// Whether lane 1 wrote `path`.
fn chat_wrote(workbench: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) -> bool {
    store(workbench, cx, |store| {
        (store.written_files().get(path)).is_some_and(|lanes| lanes.contains(&chat_lane()))
    })
}

/// Starts a new chat in `workbench`'s chat panel, by its New Chat button.
fn new_chat(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let chat = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            let panel = workbench.dock().read(cx).chat().cloned().expect("a chat");
            panel.read(cx).view().read(cx).conversation().id
        })
    };
    let before = chat(cx);
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.open_chat(window, cx)));
    draw(cx);
    let button = cx.debug_bounds("chat-new").expect("drawn");
    cx.simulate_click(button.center(), Default::default());
    draw(cx);
    assert_ne!(chat(cx), before, "a new chat");
}

/// The hunk of the chat's proposal of `path`, at `at`.
fn chat_hunk(
    proposals: &Rc<RefCell<ChatProposals>>,
    editor: &Entity<fe_gpui::EditorView>,
    path: &Path,
    at: usize,
    cx: &mut VisualTestContext,
) -> fe_buffer::HunkId {
    let proposal = proposals.borrow().proposal(path).expect("a proposal");
    editor.read_with(cx, |editor, _| {
        proposal.borrow().hunks(editor.model().buffer().current())[at].id
    })
}

#[gpui::test]
fn a_restart_during_a_tool_turn_brings_back_a_proposal_not_yet_handed_in(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let dir = record_dir(state.path(), root.path());
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);

    // The chat's turn proposes an edit, not yet handed in: nothing shows it
    // in the AI Changes panel, but lane 1 counts and records it.
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    assert!(a.read_with(a_cx, |workbench, _| workbench.ai_changes.is_none()));
    assert_eq!(chat_pending(&a, a_cx), 1);
    let record = on_disk(&dir);
    let files = &record.patches[&chat_lane()].files;
    assert_eq!(files.len(), 1, "{files:?}");
    assert_notes_restored(&files[0], root.path());

    // A restart: it comes back as lane 1's pending work.
    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    let detached = chat_detached(&b, b_cx);
    assert_eq!(detached.len(), 1, "{detached:?}");
    assert_notes_restored(&detached[0], root.path());
    assert_eq!(chat_pending(&b, b_cx), 1);
}

#[gpui::test]
fn a_refactor_preview_over_a_chat_review_keeps_lane_1s_count_and_a_restart_brings_it_back_once(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let dir = record_dir(state.path(), root.path());
    let new = root.path().join("new.txt");
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);

    // The chat's turn proposes an edit and a new file, and hands them in:
    // the AI Changes panel shows them, counted and recorded once.
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    chat_propose(&a, &proposals, "new.txt", ("", "fresh\n"), a_cx);
    hand_in(&a, &proposals, a_cx);
    assert_eq!(shown_turn(&a, a_cx).as_deref(), Some("chat:0"));
    assert_eq!(chat_pending(&a, a_cx), 2);
    assert_eq!(on_disk(&dir).patches[&chat_lane()].files.len(), 2);

    // A refactor preview takes the panel, and the chat's review goes back
    // to it: lane 1 still counts both.
    let notes = root.path().join("notes.txt");
    preview(&a, root.path(), a_cx);
    assert_eq!(chat_pending(&a, a_cx), 2);
    let summary = chat_summary(&a, a_cx);
    let files: Vec<&Path> = summary
        .files
        .iter()
        .map(|(path, _)| path.as_path())
        .collect();
    // The chat's own work, by path.
    assert_eq!(files, [new.as_path(), notes.as_path()]);

    // The record has each once, and a restart brings both back once.
    let new_file = PatchFile {
        path: new,
        change: PatchChange::New {
            text: "fresh\n".to_owned(),
            stale: false,
        },
    };
    let mut recorded = on_disk(&dir).patches[&chat_lane()].files.clone();
    recorded.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(recorded.len(), 2, "{recorded:?}");
    assert_eq!(recorded[0], new_file);
    assert_notes_restored(&recorded[1], root.path());
    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    let detached = chat_detached(&b, b_cx);
    assert_eq!(detached.len(), 2, "{detached:?}");
    assert_eq!(detached[0], new_file);
    assert_notes_restored(&detached[1], root.path());
    assert_eq!(chat_pending(&b, b_cx), 2);
}

#[gpui::test]
fn coming_back_to_a_root_before_the_worker_answered_owns_it_again(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let (first, second) = (project(), project());
    let (first_dir, second_dir) = (
        record_dir(state.path(), first.path()),
        record_dir(state.path(), second.path()),
    );
    let deletion = PatchFile {
        path: first.path().join("src/lib.go"),
        change: PatchChange::Deleted {
            expected: LIB.to_owned(),
            stale: false,
        },
    };
    write_record(&first_dir, &record_with(vec![deletion.clone()])).unwrap();
    setup(cx, state.path(), first.path());
    cx.update(|cx| kiln_shell::trust::decide(second.path(), true, cx));

    // First, second and first again, the worker answering for neither.
    let (a, a_cx) = open_root(cx, first.path());
    a_cx.run_until_parked();
    set_root(&a, second.path(), a_cx);
    a_cx.run_until_parked();
    set_root(&a, first.path(), a_cx);
    draw(a_cx);

    // Once it answers, the window owns the first root again, with its
    // record's work restored; the second's lock is given back.
    assert!(!store(&a, a_cx, LaneStore::is_local));
    assert!(lock_held(&first_dir));
    assert!(!lock_held(&second_dir));
    assert_eq!(
        store(&a, a_cx, |store| store.detached(two()).to_vec()),
        vec![deletion.clone()]
    );

    // It opens lanes, and writes them.
    let opened = open_lane(&a, "s5", a_cx).unwrap();
    draw(a_cx);
    let record = on_disk(&first_dir);
    assert!(record.lanes.iter().any(|lane| lane.id == opened));
    assert_eq!(record.patches[&two()].files, vec![deletion]);
}

// --- The API chat's own work, as it changes ---------------------------------------

#[gpui::test]
fn a_proposal_revised_with_its_count_unchanged_is_recorded_as_revised(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let dir = record_dir(state.path(), root.path());
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);

    // An edit and a new file, recorded; then both revised in the same
    // turn, still one hunk each.
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    chat_propose(&a, &proposals, "new.txt", ("", "fresh\n"), a_cx);
    assert_eq!(on_disk(&dir).patches[&chat_lane()].files.len(), 2);
    chat_propose(&a, &proposals, "notes.txt", ("TWO", "Two"), a_cx);
    chat_propose(&a, &proposals, "new.txt", ("", "fresher\n"), a_cx);
    assert_eq!(chat_pending(&a, a_cx), 2);

    // A restart brings back the revisions.
    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    let detached = chat_detached(&b, b_cx);
    assert_eq!(detached.len(), 2, "{detached:?}");
    assert_eq!(
        detached[0],
        PatchFile {
            path: root.path().join("new.txt"),
            change: PatchChange::New {
                text: "fresher\n".to_owned(),
                stale: false,
            },
        }
    );
    assert_notes_made(&detached[1], root.path(), "Two\n");
}

/// A chat's review handed in, then the chat replaced by a new one, before
/// or after a refactor preview takes the panel: the old chat's work stays
/// lane 1's, counted, recorded and restored.
fn a_replaced_chats_review_stays_lane_1s(preview_first: bool, cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    chat_propose(&a, &proposals, "new.txt", ("", "fresh\n"), a_cx);
    hand_in(&a, &proposals, a_cx);
    // Only the chat and lane 1 hold its proposals now.
    drop(proposals);

    if preview_first {
        preview(&a, root.path(), a_cx);
        new_chat(&a, a_cx);
    } else {
        new_chat(&a, a_cx);
        assert_eq!(shown_turn(&a, a_cx).as_deref(), Some("chat:0"));
        assert_eq!(chat_pending(&a, a_cx), 2);
        preview(&a, root.path(), a_cx);
    }
    // Counted and recorded again, as the next lane event would.
    a.update(a_cx, |workbench, cx| {
        workbench.sync_lanes(cx);
        workbench.save_lanes(cx);
    });
    draw(a_cx);
    assert_eq!(chat_pending(&a, a_cx), 2);
    let summary = chat_summary(&a, a_cx);
    assert_eq!(summary.files.len(), 2, "{:?}", summary.files);

    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    let detached = chat_detached(&b, b_cx);
    assert_eq!(detached.len(), 2, "{detached:?}");
    assert_eq!(detached[0].path, root.path().join("new.txt"));
    assert_notes_restored(&detached[1], root.path());
    assert_eq!(chat_pending(&b, b_cx), 2);
}

#[gpui::test]
fn a_chat_replaced_while_its_review_shows_keeps_it_lane_1s_after_a_preview(
    cx: &mut TestAppContext,
) {
    a_replaced_chats_review_stays_lane_1s(false, cx);
}

#[gpui::test]
fn a_chat_replaced_after_a_preview_took_its_review_keeps_it_lane_1s(cx: &mut TestAppContext) {
    a_replaced_chats_review_stays_lane_1s(true, cx);
}

#[gpui::test]
fn a_stale_hunk_a_later_proposal_left_stays_lane_1s_conflict(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let notes = root.path().join("notes.txt");
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);

    // Notes and other handed in, their review given back.
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    chat_propose(&a, &proposals, "other.txt", ("other", "OTHER"), a_cx);
    hand_in(&a, &proposals, a_cx);
    preview(&a, root.path(), a_cx);

    // The user edits under notes' hunk, which goes stale, and a later turn
    // proposes to notes again: the stale hunk isn't superseded.
    editor_of(&a, &notes, a_cx).update(a_cx, |editor, cx| {
        editor
            .model_mut()
            .buffer_mut()
            .edit([(4..7, "zwei")], Origin::User);
        cx.notify();
    });
    draw(a_cx);
    assert_eq!(chat_summary(&a, a_cx).conflicts, 1);
    proposals.borrow_mut().begin_turn("chat:1", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("one", "ONE"), a_cx);
    let summary = chat_summary(&a, a_cx);
    assert_eq!(summary.conflicts, 1, "{:?}", summary.files);
    let notes_counts = (summary.files.iter())
        .find(|(path, _)| *path == notes)
        .map(|(_, counts)| (counts.pending, counts.stale));
    assert_eq!(notes_counts, Some((1, 1)));
}

#[gpui::test]
fn accepting_the_last_hunk_after_a_preview_took_the_review_settles_it(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let notes = root.path().join("notes.txt");
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    hand_in(&a, &proposals, a_cx);
    preview(&a, root.path(), a_cx);

    let editor = editor_of(&a, &notes, a_cx);
    let hunk = chat_hunk(&proposals, &editor, &notes, 0, a_cx);
    editor.update(a_cx, |editor, cx| editor.accept_hunk(hunk, cx).unwrap());
    draw(a_cx);
    let lane = store(&a, a_cx, |store| store.lane(chat_lane()).cloned()).unwrap();
    assert_eq!((lane.state, lane.pending), (LaneState::Accepted, 0));
    assert!(chat_wrote(&a, &notes, a_cx));
}

#[gpui::test]
fn a_partly_accepted_proposal_rejected_after_a_preview_is_still_accepted(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let list = root.path().join("list.txt");
    fs::write(&list, "a\nb\nc\nd\ne\n").unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    chat_propose(&a, &proposals, "list.txt", ("a\n", "A\n"), a_cx);
    chat_propose(&a, &proposals, "list.txt", ("e\n", "E\n"), a_cx);
    hand_in(&a, &proposals, a_cx);
    let editor = editor_of(&a, &list, a_cx);
    let first = chat_hunk(&proposals, &editor, &list, 0, a_cx);
    editor.update(a_cx, |editor, cx| editor.accept_hunk(first, cx).unwrap());
    draw(a_cx);

    // The preview takes the review; then the rest is rejected.
    preview(&a, root.path(), a_cx);
    let notes = root.path().join("notes.txt");
    let notes_editor = editor_of(&a, &notes, a_cx);
    let rest = [
        (
            editor.clone(),
            chat_hunk(&proposals, &editor, &list, 1, a_cx),
        ),
        (
            notes_editor.clone(),
            chat_hunk(&proposals, &notes_editor, &notes, 0, a_cx),
        ),
    ];
    for (editor, hunk) in rest {
        editor.update(a_cx, |editor, cx| editor.reject_hunk(hunk, cx).unwrap());
    }
    draw(a_cx);
    let lane = store(&a, a_cx, |store| store.lane(chat_lane()).cloned()).unwrap();
    assert_eq!((lane.state, lane.pending), (LaneState::Accepted, 0));
    assert!(chat_wrote(&a, &list, a_cx));
    assert!(!chat_wrote(&a, &notes, a_cx));
}

#[gpui::test]
fn a_new_file_accepted_before_a_preview_took_its_review_is_written(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let new = root.path().join("new.txt");
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "new.txt", ("", "fresh\n"), a_cx);
    // The preview is asked for in notes' editor.
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    hand_in(&a, &proposals, a_cx);
    a_cx.update(|window, cx| {
        a.update(cx, |workbench, cx| {
            workbench.run_ai_changes_op(crate::ai_changes_panel::AiChangesOp::AcceptAll, window, cx)
        })
    });
    draw(a_cx);
    assert!(chat_wrote(&a, &new, a_cx), "as its review shows it");

    preview(&a, root.path(), a_cx);
    let lane = store(&a, a_cx, |store| store.lane(chat_lane()).cloned()).unwrap();
    assert_eq!((lane.state, lane.pending), (LaneState::Accepted, 0));
    assert!(chat_wrote(&a, &new, a_cx));
}

#[gpui::test]
fn a_user_edit_under_a_proposal_not_handed_in_counts_its_conflict_at_once(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let notes = root.path().join("notes.txt");
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    assert_eq!(chat_summary(&a, a_cx).conflicts, 0);

    editor_of(&a, &notes, a_cx).update(a_cx, |editor, cx| {
        editor
            .model_mut()
            .buffer_mut()
            .edit([(4..7, "zwei")], Origin::User);
        cx.notify();
    });
    a_cx.run_until_parked();
    assert_eq!(chat_summary(&a, a_cx).conflicts, 1);
}

#[gpui::test]
fn a_replaced_chats_stale_review_its_file_no_longer_proposed_to_stays_lane_1s(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let notes = root.path().join("notes.txt");
    setup(cx, state.path(), root.path());
    let mut app = cx.clone();
    let mut b_app = cx.clone();
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    hand_in(&a, &proposals, a_cx);

    // Its hunk goes stale, and a later turn proposes the file's text as it
    // is: no proposal takes its place, and the review shown keeps it.
    editor_of(&a, &notes, a_cx).update(a_cx, |editor, cx| {
        editor
            .model_mut()
            .buffer_mut()
            .edit([(4..7, "zwei")], Origin::User);
        cx.notify();
    });
    draw(a_cx);
    proposals.borrow_mut().begin_turn("chat:1", chat_origin());
    chat_propose(&a, &proposals, "notes.txt", ("zwei", "zwei"), a_cx);
    assert!(proposals.borrow().proposal(&notes).is_none());
    drop(proposals);

    // The chat replaced, then a preview takes the review: still lane 1's.
    let recount = |cx: &mut VisualTestContext| {
        a.update(cx, |workbench, cx| {
            workbench.sync_lanes(cx);
            workbench.save_lanes(cx);
        });
        draw(cx);
    };
    new_chat(&a, a_cx);
    recount(a_cx);
    preview(&a, root.path(), a_cx);
    recount(a_cx);
    let summary = chat_summary(&a, a_cx);
    assert_eq!((summary.pending, summary.conflicts), (1, 1));

    close(a, a_cx, &mut app);
    let (b, b_cx) = open_root(&mut b_app, root.path());
    draw(b_cx);
    let detached = chat_detached(&b, b_cx);
    assert_eq!(detached.len(), 1, "{detached:?}");
    assert_eq!(detached[0].path, notes);
}

#[gpui::test]
fn a_new_file_accepted_then_proposed_to_again_is_written_once_its_review_is_given_back(
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    let new = root.path().join("new.txt");
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let proposals = chat_proposals(&a, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    chat_propose(&a, &proposals, "new.txt", ("", "fresh\n"), a_cx);
    chat_propose(&a, &proposals, "notes.txt", ("two", "TWO"), a_cx);
    hand_in(&a, &proposals, a_cx);
    a_cx.update(|window, cx| {
        a.update(cx, |workbench, cx| {
            workbench.run_ai_changes_op(crate::ai_changes_panel::AiChangesOp::AcceptAll, window, cx)
        })
    });
    draw(a_cx);

    // A later turn edits the new file, and a preview takes the review
    // before that turn's is handed in.
    proposals.borrow_mut().begin_turn("chat:1", chat_origin());
    chat_propose(&a, &proposals, "new.txt", ("fresh", "FRESH"), a_cx);
    preview(&a, root.path(), a_cx);
    assert!(chat_wrote(&a, &new, a_cx));
}

/// Lane 1's state once a chat turn is decided in full and accepted, then
/// a fresh turn (`second`, proposing `edit` to `path`) is handed in and
/// rejected: Rejected, whatever the first turn accepted.
fn a_fresh_turn_rejected_is_rejected(
    first: &[(&str, (&str, &str))],
    second: (&str, (&str, &str)),
    cx: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    let root = text_project();
    fs::write(root.path().join("list.txt"), "a\nb\n").unwrap();
    setup(cx, state.path(), root.path());
    let (a, a_cx) = open_root(cx, root.path());
    draw(a_cx);
    let chat = chat_lane();
    let turn = |event: LaneEvent, cx: &mut VisualTestContext| {
        a.update(cx, |workbench, cx| workbench.lane_turn(chat, event, cx));
        draw(cx);
    };
    let decide_all = |op, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            a.update(cx, |workbench, cx| {
                workbench.run_ai_changes_op(op, window, cx)
            })
        });
        draw(cx);
    };
    let state_of = |cx: &mut VisualTestContext| {
        store(&a, cx, |store| store.lane(chat).map(|lane| lane.state)).unwrap()
    };
    let proposals = chat_proposals(&a, a_cx);

    turn(LaneEvent::TurnStarted, a_cx);
    proposals.borrow_mut().begin_turn("chat:0", chat_origin());
    for (path, edit) in first {
        chat_propose(&a, &proposals, path, *edit, a_cx);
    }
    hand_in(&a, &proposals, a_cx);
    turn(LaneEvent::TurnEnded, a_cx);
    decide_all(crate::ai_changes_panel::AiChangesOp::AcceptAll, a_cx);
    assert_eq!(state_of(a_cx), LaneState::Accepted);

    turn(LaneEvent::TurnStarted, a_cx);
    proposals.borrow_mut().begin_turn("chat:1", chat_origin());
    chat_propose(&a, &proposals, second.0, second.1, a_cx);
    hand_in(&a, &proposals, a_cx);
    turn(LaneEvent::TurnEnded, a_cx);
    assert_eq!(shown_turn(&a, a_cx).as_deref(), Some("chat:1"));
    decide_all(crate::ai_changes_panel::AiChangesOp::RejectAll, a_cx);
    assert_eq!(state_of(a_cx), LaneState::Rejected);
}

#[gpui::test]
fn a_fresh_turn_rejected_after_an_accepted_review_kept_by_its_live_files_is_rejected(
    cx: &mut TestAppContext,
) {
    a_fresh_turn_rejected_is_rejected(
        &[
            ("notes.txt", ("two", "TWO")),
            ("other.txt", ("other", "OTHER")),
        ],
        ("list.txt", ("a", "A")),
        cx,
    );
}

#[gpui::test]
fn a_fresh_turn_rejected_after_an_accepted_review_let_go_of_is_rejected(cx: &mut TestAppContext) {
    // The second turn's proposal takes the first's file: its review, given
    // back, is let go of.
    a_fresh_turn_rejected_is_rejected(
        &[("notes.txt", ("two", "TWO"))],
        ("notes.txt", ("TWO", "Two")),
        cx,
    );
}

#[gpui::test]
fn a_fresh_turn_rejected_after_an_accepted_new_file_is_rejected(cx: &mut TestAppContext) {
    a_fresh_turn_rejected_is_rejected(
        &[("new.txt", ("", "fresh\n"))],
        ("list.txt", ("a", "A")),
        cx,
    );
}
