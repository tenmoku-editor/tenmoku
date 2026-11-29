//! Lane ownership and the lane record ([`super`]): two windows on one root
//! through real workbenches, the record written and read back through the
//! [`RecordWorker`], and detached work restored against the text as it is
//! now.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use fe_buffer::{Buffer, HunkStatus, Origin};
use fe_editor::{
    Changeset,
    lane::{Backing, Lane, LaneId, LaneKind, LaneState},
    lane_project,
};
use gpui::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};

use super::{
    FileNow, LOCK, LaneOwners, LanePatch, LaneRecord, LaneStateDir, OwnedBy, PATCH, PatchChange,
    PatchFile, RECORD, RecordWorker, Refused, Taken, disk_now, read_record, record_dir, take_lock,
    write_record,
};
use crate::{
    Launch, Workbench,
    lanes::{LaneStore, Tally, chat_lane},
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
fn setup(cx: &mut TestAppContext, state: &Path, root: &Path) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        cx.set_global(LaneStateDir(Some(state.to_owned())));
        kiln_shell::trust::decide(root, true, cx);
    });
}

/// Runs the windows' work and the record worker's until neither has any.
fn run(cx: &mut VisualTestContext) {
    loop {
        cx.run_until_parked();
        let ran = cx.update(|_, cx| RecordWorker::of(cx).run_pending());
        if ran == 0 {
            break;
        }
    }
}

fn draw(cx: &mut VisualTestContext) {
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
fn close(workbench: Entity<Workbench>, cx: &mut VisualTestContext, app: &mut TestAppContext) {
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
fn set_root(workbench: &Entity<Workbench>, root: &Path, cx: &mut VisualTestContext) {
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
