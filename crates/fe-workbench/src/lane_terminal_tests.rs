//! Terminal lanes and Update lane ([`super`]): `agent.new_terminal`'s
//! worktree and terminal, `agent.review_lane`, the watcher starting the
//! next turn, and `agent.update_lane` bringing the user's saved tree in as
//! an imported revision, through a real workbench and repository.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use fe_buffer::HunkStatus;
use fe_command::{ContextFrame, ContextStack, Value};
use fe_editor::lane::{LaneId, LaneKind, LaneState};
use fe_gpui::{EditorView, commands::RunCommand};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::command::Invocation;

use super::{
    Decision, IMPORT_HOOK, ImportStep, Imported, LaneWorktree, LedgerChange, UpdateRefused,
    WATCH_DEBOUNCE,
    lane_worktree_tests::{lane_of, workbench_on, worktree_path},
    merge_texts,
};
use crate::{
    Workbench,
    lane_record::lane_record_tests::draw,
    lanes::lanes_tests::editor_of,
    tests::{committed_repo, git, posix_sh},
};

const TEXT: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\n";

/// A repository holding `a.txt` (`TEXT`) and `b.txt`, committed.
fn repo() -> tempfile::TempDir {
    committed_repo(&[("a.txt", TEXT), ("b.txt", "bee\n")])
}

/// A terminal agent's worktree lane, its worktree made: its id and path.
fn worktree_lane(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (LaneId, PathBuf) {
    let (id, made) = workbench
        .update(cx, |workbench, cx| {
            workbench.open_worktree_lane(
                "Agent".into(),
                "fastedit.terminal".into(),
                None,
                LaneKind::Worktree,
                cx,
            )
        })
        .unwrap();
    made.detach();
    draw(cx);
    let path = worktree_path(workbench, id, cx).expect("made");
    (id, path)
}

/// Lane `id`'s revisions, as whether each is imported.
fn revisions(workbench: &Entity<Workbench>, id: LaneId, cx: &mut VisualTestContext) -> Vec<bool> {
    workbench.read_with(cx, |workbench, cx| {
        let worktree = workbench.lanes.read(cx).worktree(id).expect("a worktree");
        (worktree.refs.revisions.iter())
            .map(|revision| revision.imported)
            .collect()
    })
}

/// Revision `k`'s hunks of the file named `name`, as old and new texts.
fn ledger(
    workbench: &Entity<Workbench>,
    id: LaneId,
    k: u32,
    cx: &mut VisualTestContext,
) -> Vec<(String, Vec<(String, String)>)> {
    workbench.read_with(cx, |workbench, cx| {
        let worktree = workbench.lanes.read(cx).worktree(id).expect("a worktree");
        (worktree.ledger.revisions[&k].iter())
            .map(|file| {
                let name = file
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let hunks = match &file.change {
                    LedgerChange::Hunks { hunks } => (hunks.iter())
                        .map(|hunk| (hunk.old_text.clone(), hunk.new_text.clone()))
                        .collect(),
                    _ => Vec::new(),
                };
                (name, hunks)
            })
            .collect()
    })
}

/// Runs `command` for lane `id`, as the Changes panel's Review and a
/// toast's action do.
fn run(workbench: &Entity<Workbench>, command: &str, id: LaneId, cx: &mut VisualTestContext) {
    invoke(
        workbench,
        command,
        Value::from_iter([("lane", id.get())]),
        cx,
    );
}

fn invoke(workbench: &Entity<Workbench>, command: &str, args: Value, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        if window.focused(cx).is_none() {
            window.focus(&workbench.focus_handle(cx), cx);
        }
    });
    let invocation = Invocation::of(command)
        .unwrap()
        .args(args)
        .context(ContextStack::new().with(ContextFrame::new("workbench")));
    cx.update(|window, cx| window.dispatch_action(Box::new(RunCommand(invocation)), cx));
    draw(cx);
}

/// Update lane on lane `id`, run to its end.
fn update(
    workbench: &Entity<Workbench>,
    id: LaneId,
    cx: &mut VisualTestContext,
) -> Result<(), UpdateRefused> {
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = result.clone();
    workbench.update(cx, |workbench, cx| {
        let updated = workbench.bring_into_lane(id, cx);
        cx.spawn(async move |_, _| *out.borrow_mut() = Some(updated.await))
            .detach();
    });
    draw(cx);
    result.take().expect("done")
}

/// Opens `path` in the active pane, and reads it.
fn open(workbench: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path.to_owned(), window, cx)));
    draw(cx);
}

/// Opens `path` and decides its pending hunks, `accept` saying which new
/// texts are accepted; the rest are rejected.
fn decide(
    workbench: &Entity<Workbench>,
    path: &Path,
    accept: &[&str],
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    open(workbench, path, cx);
    let editor = editor_of(workbench, path, cx);
    let pending: Vec<_> = editor.read_with(cx, |editor, _| {
        let snapshot = editor.model().buffer().snapshot();
        (editor.proposals().iter())
            .flat_map(|proposal| proposal.borrow().hunks(&snapshot))
            .filter(|hunk| hunk.status == HunkStatus::Pending)
            .map(|hunk| (hunk.id, accept.contains(&&*hunk.new_text)))
            .collect()
    });
    assert!(!pending.is_empty(), "hunks to decide in {}", path.display());
    for (hunk, accepted) in pending {
        editor.update(cx, |editor, cx| match accepted {
            true => drop(editor.accept_hunk(hunk, cx).unwrap()),
            false => editor.reject_hunk(hunk, cx).unwrap(),
        });
        draw(cx);
    }
    editor
}

/// Rejects every hunk lane `id` has undecided.
fn reject_all(workbench: &Entity<Workbench>, id: LaneId, cx: &mut VisualTestContext) {
    workbench.update(cx, |workbench, cx| workbench.reject_lane_work(id, cx));
    draw(cx);
}

/// Saves `editor`'s text to `path`, as the user's save does.
fn save(editor: &Entity<EditorView>, path: &Path, cx: &mut VisualTestContext) {
    let text = editor.read_with(cx, |editor, _| editor.model().buffer().text().to_string());
    fs::write(path, text).unwrap();
    draw(cx);
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn replace(path: &Path, from: &str, to: &str) {
    fs::write(path, read(path).replacen(from, to, 1)).unwrap();
}

#[gpui::test]
fn update_lane_is_refused_with_an_undecided_revision(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    replace(&path.join("a.txt"), "two", "TWO");
    replace(&path.join("a.txt"), "eight", "EIGHT");
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::PendingReview
    );
    fs::write(root.path().join("mine.txt"), "mine\n").unwrap();

    let refused = update(&workbench, id, cx);
    assert!(
        matches!(refused, Err(UpdateRefused::Undecided(1))),
        "{refused:?}"
    );
    assert_eq!(
        refused.unwrap_err().message(),
        "Decide every change in revision 1 before updating the lane"
    );
    assert!(!path.join("mine.txt").exists(), "nothing was brought in");
    assert_eq!(revisions(&workbench, id, cx), [false]);

    // One hunk of two decided is not enough.
    open(&workbench, &a, cx);
    let editor = editor_of(&workbench, &a, cx);
    let first = editor.read_with(cx, |editor, _| {
        let snapshot = editor.model().buffer().snapshot();
        editor.proposals()[0].borrow().hunks(&snapshot)[0].id
    });
    editor.update(cx, |editor, cx| editor.reject_hunk(first, cx).unwrap());
    draw(cx);
    let refused = update(&workbench, id, cx);
    assert!(
        matches!(refused, Err(UpdateRefused::Undecided(1))),
        "{refused:?}"
    );

    // All decided, but the agent has written since: refused too.
    decide(&workbench, &a, &[], cx);
    replace(&path.join("b.txt"), "bee", "BEE");
    let refused = update(&workbench, id, cx);
    assert!(
        matches!(refused, Err(UpdateRefused::Changed)),
        "{refused:?}"
    );
    assert!(!path.join("mine.txt").exists());
}

#[gpui::test]
fn after_update_lane_the_users_changes_are_not_in_the_next_review(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (a, b) = (root.path().join("a.txt"), root.path().join("b.txt"));
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    replace(&path.join("a.txt"), "two", "TWO");
    replace(&path.join("a.txt"), "eight", "EIGHT");
    run(&workbench, "agent.review_lane", id, cx);
    // `TWO` accepted and saved, `EIGHT` rejected.
    let editor = decide(&workbench, &a, &["TWO\n"], cx);
    save(&editor, &a, cx);
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::Accepted
    );

    // The user's own work: another row of a.txt, b.txt deleted, a new file.
    let at = read(&a).find("five").unwrap();
    editor.update(cx, |editor, cx| {
        editor.select_and_reveal(at..at + "five".len(), cx)
    });
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_input("5");
    save(&editor, &a, cx);
    fs::remove_file(&b).unwrap();
    fs::create_dir(root.path().join("dir")).unwrap();
    fs::write(root.path().join("dir/mine.txt"), "mine\n").unwrap();
    draw(cx);

    update(&workbench, id, cx).unwrap();
    assert_eq!(revisions(&workbench, id, cx), [false, true]);
    // Merged into the worktree, the rejected hunk still there.
    assert_eq!(
        read(&path.join("a.txt")),
        TEXT.replace("two", "TWO")
            .replace("five", "5")
            .replace("eight", "EIGHT")
    );
    assert!(!path.join("b.txt").exists());
    assert_eq!(read(&path.join("dir/mine.txt")), "mine\n");
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::Accepted
    );
    // The user's tree and index are as they were.
    assert_eq!(
        git(root.path(), &["diff", "--cached", "--name-only"]),
        "",
        "nothing staged"
    );

    // The next review is the agent's change alone.
    replace(&path.join("a.txt"), "three", "THREE");
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(revisions(&workbench, id, cx), [false, true, false]);
    assert_eq!(
        ledger(&workbench, id, 3, cx),
        [(
            "a.txt".to_owned(),
            vec![("three\n".to_owned(), "THREE\n".to_owned())]
        )]
    );
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::PendingReview
    );

    // A second update merges from the first: the accepted row, changed
    // again by the agent alone, is no conflict.
    reject_all(&workbench, id, cx);
    replace(&path.join("a.txt"), "TWO", "2");
    run(&workbench, "agent.review_lane", id, cx);
    reject_all(&workbench, id, cx);
    update(&workbench, id, cx).unwrap();
    assert!(read(&path.join("a.txt")).contains("2\nTHREE\n"));
}

#[gpui::test]
fn a_revision_whose_hunks_all_came_stale_is_still_to_review(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");
    replace(&path.join("a.txt"), "two", "TWO");
    run(&workbench, "agent.review_lane", id, cx);
    let lane = lane_of(&workbench, id, cx).expect("a lane");
    assert_eq!((lane.state, lane.pending), (LaneState::PendingReview, 1));
}

#[gpui::test]
fn update_lane_writes_nothing_when_a_file_conflicts(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    replace(&path.join("a.txt"), "two", "TWO");
    run(&workbench, "agent.review_lane", id, cx);
    decide(&workbench, &root.path().join("a.txt"), &[], cx);
    replace(&root.path().join("a.txt"), "two", "mine");
    fs::write(root.path().join("new.txt"), "mine\n").unwrap();
    draw(cx);

    let refused = update(&workbench, id, cx);
    let Err(UpdateRefused::Conflicts(files)) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(files, [PathBuf::from("a.txt")]);
    assert!(!path.join("new.txt").exists());
    assert_eq!(read(&path.join("a.txt")), TEXT.replace("two", "TWO"));
    assert_eq!(revisions(&workbench, id, cx), [false]);
}

#[cfg(unix)]
#[gpui::test]
fn update_lane_does_not_write_through_a_link_the_agent_made(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let outside = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    std::os::unix::fs::symlink(outside.path(), path.join("dir")).unwrap();
    run(&workbench, "agent.review_lane", id, cx);
    // The link, a new file, is rejected.
    workbench.update(cx, |workbench, cx| {
        workbench.lanes.update(cx, |store, _| {
            let mut worktree = store.worktree(id).unwrap().clone();
            worktree.ledger.revisions.insert(1, Vec::new());
            store.set_worktree(worktree);
        })
    });
    fs::create_dir(root.path().join("dir")).unwrap();
    fs::write(root.path().join("dir/mine.txt"), "mine\n").unwrap();

    let refused = update(&workbench, id, cx);
    assert!(
        matches!(refused, Err(UpdateRefused::Conflicts(_))),
        "{refused:?}"
    );
    assert!(!outside.path().join("mine.txt").exists());
}

#[test]
fn merged_texts_take_both_sides_rows_and_keep_line_endings() {
    let merged = merge_texts(
        TEXT,
        &TEXT.replace("two", "TWO\nmore"),
        &TEXT.replace("eight", "8"),
    );
    assert_eq!(
        merged,
        Some(TEXT.replace("two", "TWO\nmore").replace("eight", "8"))
    );
    // The same change on both sides is made once.
    let both = TEXT.replace("two", "TWO");
    assert_eq!(merge_texts(TEXT, &both, &both), Some(both.clone()));
    assert_eq!(merge_texts(TEXT, &both, &TEXT.replace("two", "2")), None);
    assert_eq!(merge_texts(TEXT, &both, &TEXT.replace("three", "3")), None);
    let crlf = |text: &str| text.replace('\n', "\r\n");
    assert_eq!(
        merge_texts(&crlf(TEXT), &crlf(&both), &crlf(&TEXT.replace("nine", "9"))),
        Some(crlf(&both.replace("nine", "9")))
    );
}

/// Draws, letting the watcher's debounce pass, until `done`.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.executor().advance_clock(WATCH_DEBOUNCE);
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[gpui::test]
fn a_running_terminal_lane_is_reviewed_decided_and_written_again(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let a = root.path().join("a.txt");
    let marker = state.path().join("cwd");
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    // The terminal's program says where it started, and runs until it reads
    // a line.
    let terminal = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    let sh = posix_sh().to_string_lossy().into_owned();
    let script = r#"pwd > "$0.part" && mv "$0.part" "$0"; read line"#;
    let arg = marker.to_string_lossy().replace('\\', "/");
    terminal.update(cx, |terminal, _| {
        terminal.set_shell(&sh, &["-c", script, &arg])
    });
    invoke(&workbench, "agent.new_terminal", Value::Null, cx);
    let id = LaneId::from_number(2).unwrap();
    let path = worktree_path(&workbench, id, cx).expect("made");
    until(cx, "the terminal's program", |_| marker.exists());
    let cwd = PathBuf::from(read(&marker).trim());
    if !cfg!(windows) {
        assert_eq!(
            dunce::canonicalize(cwd).unwrap(),
            dunce::canonicalize(&path).unwrap()
        );
    }
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::Working
    );

    // Reviewed.
    replace(&path.join("a.txt"), "two", "TWO");
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::PendingReview
    );
    // Decided.
    decide(&workbench, &a, &["TWO\n"], cx);
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::Accepted
    );
    // Written to again: the watcher's debounced check starts the next turn.
    // The test runs that check itself each round instead of waiting for an
    // FSEvents event, whose delivery latency is unbounded under load.
    replace(&path.join("a.txt"), "eight", "EIGHT");
    until(cx, "the lane working again", |cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.check_lane_tree(id, cx).detach()
        });
        lane_of(&workbench, id, cx).expect("a lane").state == LaneState::Working
    });
    // And back to review at its next Review lane.
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::PendingReview
    );
    assert_eq!(revisions(&workbench, id, cx), [false, false]);

    // Its process exiting freezes what it wrote last, and ends the lane.
    replace(&path.join("a.txt"), "five", "FIVE");
    let view = terminal.read_with(cx, |terminal, _| {
        terminal.view().cloned().expect("a session")
    });
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    drop(view);
    cx.simulate_input("done");
    cx.simulate_keystrokes("enter");
    until(cx, "the lane ended", |cx| {
        lane_of(&workbench, id, cx).expect("a lane").state == LaneState::Abandoned
    });
    assert_eq!(revisions(&workbench, id, cx), [false, false, false]);
}

#[gpui::test]
fn review_lane_shows_a_worktree_lanes_changed_new_and_deleted_files(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    let a = root.path().join("a.txt");
    open(&workbench, &a, cx);
    let editor = workbench.read_with(cx, |w, cx| w.active_editor(cx).cloned().unwrap());
    replace(&path.join("a.txt"), "two", "TWO");
    std::fs::write(path.join("new.txt"), "new\n").unwrap();
    std::fs::remove_file(path.join("b.txt")).unwrap();
    run(&workbench, "agent.review_lane", id, cx);

    workbench.read_with(cx, |workbench, _| {
        let state = workbench.ai_changes.as_ref().expect("the panel's turn");
        assert_eq!(state.lane, Some(id));
        let turn = &state.changeset;
        assert!(turn.new_file_text(&root.path().join("new.txt")).is_some());
        assert!(turn.deleted_file_text(&root.path().join("b.txt")).is_some());
    });
    editor.read_with(cx, |editor, _| assert_eq!(editor.proposals().len(), 1));
    // The panel's turn is the ledger's, not the record's patches.
    let record = workbench.update(cx, |workbench, cx| workbench.lane_record(cx));
    assert!(!record.patches.contains_key(&id));

    editor.update(cx, |editor, cx| {
        let snapshot = editor.model().buffer().snapshot();
        let hunks = editor.proposals()[0].borrow().hunks(&snapshot);
        editor.accept_hunk(hunks[0].id, cx).unwrap();
    });
    draw(cx);
    assert!(workbench.read_with(cx, |workbench, cx| {
        let worktree = workbench.lanes.read(cx).worktree(id).unwrap();
        (worktree.ledger.revisions[&1].iter()).any(|file| {
            matches!(&file.change, LedgerChange::Hunks { hunks }
                if hunks.iter().all(|hunk| hunk.decision == Decision::Accepted))
        })
    }));
    assert_eq!(lane_of(&workbench, id, cx).expect("a lane").pending, 2);
    // Rejecting all of the lane's work reaches the shown turn.
    reject_all(&workbench, id, cx);
    let lane = lane_of(&workbench, id, cx).expect("a lane");
    assert_eq!((lane.state, lane.pending), (LaneState::Accepted, 0));
    assert!(workbench.read_with(cx, |workbench, cx| {
        let worktree = workbench.lanes.read(cx).worktree(id).unwrap();
        worktree.undecided().is_empty()
    }));
}

#[gpui::test]
fn a_write_during_a_freeze_is_checked_once_the_freeze_is_in(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    replace(&path.join("a.txt"), "two", "TWO");
    run(&workbench, "agent.review_lane", id, cx);

    // A freeze still running as the watcher's check comes.
    let namespace = workbench.update(cx, |workbench, cx| {
        workbench.lanes.update(cx, |store, _| {
            let namespace = store.worktree(id).unwrap().refs.namespace.clone();
            (store.worktree_jobs.freezing).insert(namespace.clone(), (0, false));
            namespace
        })
    });
    replace(&path.join("a.txt"), "three", "THREE");
    let check = workbench.update(cx, |workbench, cx| workbench.check_lane_tree(id, cx));
    cx.run_until_parked();
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::PendingReview
    );
    workbench.update(cx, |workbench, cx| {
        workbench.freeze_done(&namespace, 0, cx);
    });
    check.detach();
    draw(cx);
    assert_eq!(
        lane_of(&workbench, id, cx).expect("a lane").state,
        LaneState::Working
    );
}

/// Runs Update lane's import of lane `id` here, with `hook` run at each of
/// its steps, and takes what it brought in.
fn import_with(
    workbench: &Entity<Workbench>,
    id: LaneId,
    cx: &mut VisualTestContext,
    hook: impl FnMut(ImportStep<'_>) + 'static,
) -> Result<(), UpdateRefused> {
    let (refs, root, grant) = workbench.update(cx, |workbench, cx| {
        workbench.sync_lanes(cx);
        let refs = (workbench.lanes.read(cx).worktree(id).unwrap())
            .refs
            .clone();
        let (root, grant) = workbench.lane_git(cx).expect("trusted");
        (refs, root, grant)
    });
    IMPORT_HOOK.set(Some(Box::new(hook)));
    let imported: Result<Imported, _> = LaneWorktree::import(&refs, &root, &grant);
    IMPORT_HOOK.set(None);
    let taken = workbench.update(cx, |workbench, cx| workbench.imported(id, imported?, cx));
    draw(cx);
    taken
}

/// A worktree lane whose agent has changed nothing, reviewed.
fn reviewed_lane(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (LaneId, PathBuf) {
    let (id, path) = worktree_lane(workbench, cx);
    run(workbench, "agent.review_lane", id, cx);
    (id, path)
}

/// The names of the files lane `id`'s revision `k` has to review.
fn reviewed(
    workbench: &Entity<Workbench>,
    id: LaneId,
    k: u32,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let files = ledger(workbench, id, k, cx);
    files.into_iter().map(|(name, _)| name).collect()
}

#[gpui::test]
fn what_the_agent_writes_during_an_update_is_in_the_next_review(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");

    let agent = path.join("agent.txt");
    import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Write(_)) {
            fs::write(&agent, "agent\n").unwrap();
        }
    })
    .unwrap();
    assert_eq!(revisions(&workbench, id, cx), [true]);
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(revisions(&workbench, id, cx), [true, false]);
    assert_eq!(reviewed(&workbench, id, 2, cx), ["agent.txt"]);
}

#[gpui::test]
fn an_update_stopped_partway_leaves_nothing_of_the_users_to_review(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");
    replace(&root.path().join("b.txt"), "bee", "mine");

    // The agent writes b.txt as the update reaches it.
    let theirs = path.join("b.txt");
    let stopped = import_with(&workbench, id, cx, move |step| {
        if step == ImportStep::Write(Path::new("b.txt")) {
            fs::write(&theirs, "agent\n").unwrap();
        }
    });
    assert!(
        matches!(stopped, Err(UpdateRefused::Partly(_))),
        "{stopped:?}"
    );
    assert_eq!(read(&path.join("a.txt")), TEXT.replace("two", "mine"));
    assert_eq!(read(&path.join("b.txt")), "agent\n");
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(reviewed(&workbench, id, 2, cx), ["b.txt"]);
}

#[gpui::test]
fn an_update_brings_the_frozen_tree_not_the_users_live_files(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    fs::write(root.path().join("new.txt"), "frozen\n").unwrap();
    replace(&root.path().join("a.txt"), "two", "frozen");

    let user = root.path().to_owned();
    import_with(&workbench, id, cx, move |step| {
        if step == ImportStep::Snapshot {
            fs::write(user.join("new.txt"), "later\n").unwrap();
            fs::remove_file(user.join("a.txt")).unwrap();
        }
    })
    .unwrap();
    assert_eq!(read(&path.join("new.txt")), "frozen\n");
    assert_eq!(read(&path.join("a.txt")), TEXT.replace("two", "frozen"));
}

#[cfg(unix)]
#[gpui::test]
fn a_folder_swapped_for_a_link_during_an_update_is_not_written_through(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("dir")).unwrap();
    fs::write(root.path().join("dir/kept.txt"), "kept\n").unwrap();
    git(root.path(), &["add", "."]);
    git(root.path(), &["commit", "-q", "-m", "dir"]);
    fs::write(outside.path().join("kept.txt"), "kept\n").unwrap();
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    fs::remove_file(root.path().join("dir/kept.txt")).unwrap();
    fs::write(root.path().join("dir/new.txt"), "mine\n").unwrap();

    let (dir, target) = (path.join("dir"), outside.path().to_owned());
    let mut swapped = false;
    let refused = import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Write(_)) && !std::mem::replace(&mut swapped, true) {
            fs::rename(&dir, dir.with_extension("moved")).unwrap();
            std::os::unix::fs::symlink(&target, &dir).unwrap();
        }
    });
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(read(&outside.path().join("kept.txt")), "kept\n");
    assert!(!outside.path().join("new.txt").exists());
}

#[cfg(unix)]
#[gpui::test]
fn update_lane_merges_modes_and_refuses_a_change_of_type(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let executable = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o100 != 0;
    let chmod = |path: &Path| {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = worktree_lane(&workbench, cx);
    // The agent edits a script the user only makes executable.
    replace(&path.join("a.txt"), "two", "TWO");
    run(&workbench, "agent.review_lane", id, cx);
    decide(&workbench, &root.path().join("a.txt"), &[], cx);
    chmod(&root.path().join("a.txt"));
    std::os::unix::fs::symlink("a.txt", root.path().join("link")).unwrap();

    update(&workbench, id, cx).unwrap();
    assert!(executable(&path.join("a.txt")));
    assert_eq!(read(&path.join("a.txt")), TEXT.replace("two", "TWO"));
    assert_eq!(
        fs::read_link(path.join("link")).unwrap(),
        PathBuf::from("a.txt")
    );
    // Nothing of either shows as the agent's.
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(revisions(&workbench, id, cx), [false, true]);

    // The agent edits b.txt, which the user makes a link.
    replace(&path.join("b.txt"), "bee", "agent");
    run(&workbench, "agent.review_lane", id, cx);
    reject_all(&workbench, id, cx);
    fs::remove_file(root.path().join("b.txt")).unwrap();
    std::os::unix::fs::symlink("a.txt", root.path().join("b.txt")).unwrap();
    let refused = update(&workbench, id, cx);
    let Err(UpdateRefused::Conflicts(files)) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(files, [PathBuf::from("b.txt")]);
    assert_eq!(read(&path.join("b.txt")), "agent\n");
}

#[gpui::test]
fn update_lane_writes_files_as_a_checkout_does(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    git(root.path(), &["config", "core.autocrlf", "true"]);
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    fs::write(root.path().join("new.txt"), "one\r\ntwo\r\n").unwrap();

    update(&workbench, id, cx).unwrap();
    assert_eq!(read(&path.join("new.txt")), "one\r\ntwo\r\n");
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(revisions(&workbench, id, cx), [true]);
}

#[gpui::test]
fn an_update_stopped_partway_runs_no_git_to_record_what_it_wrote(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");
    replace(&root.path().join("b.txt"), "bee", "mine");

    // As b.txt is reached, the agent writes it and the revision's ref is
    // locked: no commit could land there now.
    let key = kiln::core::layout::layout_key(root.path());
    let lock = (root.path()).join(format!(
        ".git/refs/tenmoku/lanes/{key}/{}/r1.lock",
        id.get()
    ));
    let (theirs, held) = (path.join("b.txt"), lock.clone());
    let stopped = import_with(&workbench, id, cx, move |step| {
        if step == ImportStep::Write(Path::new("b.txt")) {
            fs::write(&theirs, "agent\n").unwrap();
            fs::write(&held, "").unwrap();
        }
    });
    assert!(
        matches!(stopped, Err(UpdateRefused::Partly(_))),
        "{stopped:?}"
    );
    assert_eq!(revisions(&workbench, id, cx), [true]);
    fs::remove_file(lock).unwrap();
    run(&workbench, "agent.review_lane", id, cx);
    assert_eq!(reviewed(&workbench, id, 2, cx), ["b.txt"]);
}

/// The names in `dir` of the files an update wrote and left there.
fn left_aside(dir: &Path) -> Vec<PathBuf> {
    (fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains(".tenmoku-"))
        .collect()
}
#[gpui::test]
fn what_the_agent_saves_after_a_files_check_is_not_replaced(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");

    let file = path.join("a.txt");
    let refused = import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Checked(_)) {
            fs::write(&file, "agent\n").unwrap();
        }
    });
    assert!(
        matches!(refused, Err(UpdateRefused::Changed)),
        "{refused:?}"
    );
    assert_eq!(read(&path.join("a.txt")), "agent\n");
    assert_eq!(left_aside(&path), Vec::<PathBuf>::new());
}

#[gpui::test]
fn what_the_agent_saves_after_a_files_check_is_not_removed(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    fs::remove_file(root.path().join("b.txt")).unwrap();

    let file = path.join("b.txt");
    let refused = import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Checked(_)) {
            fs::write(&file, "agent\n").unwrap();
        }
    });
    assert!(
        matches!(refused, Err(UpdateRefused::Changed)),
        "{refused:?}"
    );
    assert_eq!(read(&path.join("b.txt")), "agent\n");
    assert_eq!(left_aside(&path), Vec::<PathBuf>::new());
}

#[gpui::test]
fn a_file_the_agent_saves_while_the_old_one_is_aside_stands(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");

    let file = path.join("a.txt");
    let refused = import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Displaced(_)) {
            fs::write(&file, "agent\n").unwrap();
        }
    });
    assert!(
        matches!(refused, Err(UpdateRefused::Changed)),
        "{refused:?}"
    );
    assert_eq!(read(&path.join("a.txt")), "agent\n");
    assert_eq!(left_aside(&path), Vec::<PathBuf>::new());
}

/// The texts of the files Update lane moved out of the worktree at `path`.
fn displaced(path: &Path) -> Vec<String> {
    (fs::read_dir(super::displaced_dir(path)).unwrap())
        .map(|entry| read(&entry.unwrap().path()))
        .collect()
}

/// Opens `path`, as an agent's process holding it open does.
fn held_open(path: &Path) -> fs::File {
    fs::OpenOptions::new().append(true).open(path).unwrap()
}

#[gpui::test]
fn writes_through_a_handle_open_on_a_replaced_file_are_kept(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");

    let mut held = held_open(&path.join("a.txt"));
    let mut later = held.try_clone().unwrap();
    import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Displaced(_)) {
            held.write_all(b"during\n").unwrap();
        }
    })
    .unwrap();
    later.write_all(b"after\n").unwrap();
    assert_eq!(read(&path.join("a.txt")), TEXT.replace("two", "mine"));
    assert_eq!(displaced(&path), [format!("{TEXT}during\nafter\n")]);
}

#[gpui::test]
fn writes_through_a_handle_open_on_a_removed_file_are_kept(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    fs::remove_file(root.path().join("b.txt")).unwrap();

    let mut held = held_open(&path.join("b.txt"));
    import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Displaced(_)) {
            held.write_all(b"during\n").unwrap();
        }
    })
    .unwrap();
    assert!(!path.join("b.txt").exists());
    assert_eq!(displaced(&path), ["bee\nduring\n"]);
}

#[gpui::test]
fn writes_through_a_handle_are_kept_when_the_agent_takes_the_name(cx: &mut TestAppContext) {
    let (root, state) = (repo(), tempfile::tempdir().unwrap());
    let (workbench, cx) = workbench_on(root.path(), state.path(), cx);
    let (id, path) = reviewed_lane(&workbench, cx);
    replace(&root.path().join("a.txt"), "two", "mine");

    let mut held = held_open(&path.join("a.txt"));
    let file = path.join("a.txt");
    let refused = import_with(&workbench, id, cx, move |step| {
        if matches!(step, ImportStep::Displaced(_)) {
            fs::write(&file, "agent\n").unwrap();
            held.write_all(b"during\n").unwrap();
        }
    });
    assert!(
        matches!(refused, Err(UpdateRefused::Changed)),
        "{refused:?}"
    );
    assert_eq!(read(&path.join("a.txt")), "agent\n");
    assert_eq!(displaced(&path), [format!("{TEXT}during\n")]);
    assert_eq!(left_aside(&path), Vec::<PathBuf>::new());
}
