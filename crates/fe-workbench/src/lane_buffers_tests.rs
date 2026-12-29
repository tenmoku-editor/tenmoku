//! One buffer per path for every lane ([`super`]): lanes proposing on a
//! file no editor shows, through real workbenches; accepting there opening
//! the file's tab first, and hot exit backing it up; an editor opened on
//! the file taking the lanes' buffer; the buffer following the disk; and a
//! closed file's hunks detached and restored over discarded edits.

use std::{cell::RefCell, path::Path, rc::Rc};

use fe_buffer::{BufferId, HunkStatus, Origin, ProposedChange};
use fe_editor::lane::{Backing, LaneId, LaneKind};
use fe_gpui::EditorView;
use fe_project::FsChange;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{
    Launch, Workbench,
    disk_sync::tests::rewrite,
    tests::open,
    workbench::hot_exit::{
        BACKUP_DELAY,
        tests::{self as hot_exit, backups, draw, open_path, run},
    },
};

const AGENT: &str = "acp.claude-agent";
const TEXT: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

/// A folder holding `a.txt`, of [`TEXT`], under the real temp folder, so
/// its path is canonical.
fn project() -> tempfile::TempDir {
    let temp = dunce::canonicalize(std::env::temp_dir()).unwrap();
    let dir = tempfile::tempdir_in(temp).unwrap();
    std::fs::write(dir.path().join("a.txt"), TEXT).unwrap();
    dir
}

/// A workbench on `root`, with no file open.
fn opened<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let (workbench, cx, _) = open(cx, launch);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    (workbench, cx)
}

fn origin(session: &str) -> Origin {
    Origin::Ai {
        agent: AGENT.into(),
        session: session.into(),
    }
}

/// Opens an external lane for `session`, sharing the user's files.
fn lane(workbench: &Entity<Workbench>, session: &str, cx: &mut VisualTestContext) -> LaneId {
    workbench.update(cx, |workbench, cx| {
        let opened = workbench.open_lane(
            "Claude Agent".into(),
            AGENT.into(),
            Some(session.into()),
            LaneKind::External { host: "acp".into() },
            Backing::Shared,
            cx,
        );
        opened.expect("the lane opens")
    })
}

/// Lane `id` (of `session`) proposes, in `path`, each `(old, new)`: the
/// first `old` replaced by `new`.
fn propose(
    workbench: &Entity<Workbench>,
    (id, session): (LaneId, &str),
    path: &Path,
    edits: &[(&str, &str)],
    cx: &mut VisualTestContext,
) -> Rc<RefCell<ProposedChange>> {
    let proposal = workbench.update(cx, |workbench, cx| {
        workbench.lane_propose(
            id,
            path,
            |snapshot| {
                let text = snapshot.text().to_string();
                let edits = edits.iter().map(|(old, new)| {
                    let at = text.find(old).expect("the old text is there");
                    (at..at + old.len(), *new)
                });
                ProposedChange::from_edits(snapshot, edits, origin(session))
            },
            cx,
        )
    });
    draw(cx);
    proposal.expect("the file reads")
}

/// `proposal`'s hunks' statuses, read against its buffer as it is now.
fn statuses(
    workbench: &Entity<Workbench>,
    proposal: &Rc<RefCell<ProposedChange>>,
    cx: &mut VisualTestContext,
) -> Vec<HunkStatus> {
    let buffer = proposal.borrow().buffer();
    let snapshot = workbench.read_with(cx, |workbench, cx| workbench.lane_snapshot(buffer, cx));
    let snapshot = snapshot.expect("the buffer is held");
    (proposal.borrow().hunks(&snapshot).iter())
        .map(|hunk| hunk.status)
        .collect()
}

fn hunk(
    workbench: &Entity<Workbench>,
    proposal: &Rc<RefCell<ProposedChange>>,
    ix: usize,
    cx: &mut VisualTestContext,
) -> fe_buffer::HunkId {
    let buffer = proposal.borrow().buffer();
    let snapshot = workbench.read_with(cx, |workbench, cx| workbench.lane_snapshot(buffer, cx));
    proposal.borrow().hunks(&snapshot.unwrap())[ix].id
}

fn decide(
    workbench: &Entity<Workbench>,
    id: LaneId,
    hunk: fe_buffer::HunkId,
    accept: bool,
    cx: &mut VisualTestContext,
) {
    let decided = workbench.update(cx, |workbench, cx| {
        workbench.decide_lane_hunk(id, hunk, accept, cx)
    });
    draw(cx);
    decided.expect("decided");
}

fn editors(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<Entity<EditorView>> {
    workbench.read_with(cx, |workbench, cx| workbench.open_editors(cx))
}

fn editor_of(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Option<Entity<EditorView>> {
    (editors(workbench, cx).into_iter())
        .find(|editor| editor.read_with(cx, |editor, _| editor.model().path() == Some(path)))
}

fn buffer_of(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> BufferId {
    editor.read_with(cx, |editor, _| editor.model().buffer().id())
}

/// A watcher batch naming `path`.
fn fs_changed(workbench: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) {
    let changes = [FsChange::Path(path.to_owned())];
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.disk_fs_changed(&changes, window, cx)
        })
    });
    draw(cx);
}

/// The text of the buffer the lanes hold for `buffer`, and whether it's
/// dirty.
fn held_text(
    workbench: &Entity<Workbench>,
    buffer: BufferId,
    cx: &mut VisualTestContext,
) -> Option<(String, bool)> {
    workbench.read_with(cx, |workbench, cx| {
        let buffers = workbench.lane_buffers(cx);
        let buffers = buffers.borrow();
        buffers.with_model(buffer, |model| {
            (model.buffer().text().to_string(), model.is_dirty())
        })
    })
}

/// Lane `id`'s stale hunks not yet rejected, as last counted.
fn conflicts(workbench: &Entity<Workbench>, id: LaneId, cx: &mut VisualTestContext) -> usize {
    workbench.read_with(cx, |workbench, cx| {
        let summaries = workbench.lanes.read(cx).summaries();
        (summaries.into_iter())
            .find(|summary| summary.id == id)
            .map_or(0, |summary| summary.conflicts)
    })
}

#[gpui::test]
fn two_lanes_on_one_unopened_file_share_a_buffer_and_accepting_one_stales_the_other(
    cx: &mut TestAppContext,
) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let (two, three) = (lane(&workbench, "s2", cx), lane(&workbench, "s3", cx));
    let ours = propose(&workbench, (two, "s2"), &path, &[("two", "TWO")], cx);
    let theirs = propose(&workbench, (three, "s3"), &path, &[("two", "2")], cx);
    assert_eq!(ours.borrow().buffer(), theirs.borrow().buffer());
    assert!(
        editors(&workbench, cx).is_empty(),
        "a background lane opens no tab"
    );
    assert_eq!(statuses(&workbench, &theirs, cx), [HunkStatus::Pending]);

    let accepted = hunk(&workbench, &ours, 0, cx);
    decide(&workbench, two, accepted, true, cx);
    assert_eq!(statuses(&workbench, &ours, cx), [HunkStatus::Accepted]);
    assert_eq!(statuses(&workbench, &theirs, cx), [HunkStatus::Stale]);
    assert_eq!(conflicts(&workbench, three, cx), 1);
    // The one buffer is the tab's now.
    let editor = editor_of(&workbench, &path, cx).expect("accepting opened it");
    assert_eq!(buffer_of(&editor, cx), theirs.borrow().buffer());
}

#[gpui::test]
fn accepting_the_last_hunk_of_a_background_file_opens_it_unfocused_dirty_and_backed_up(
    cx: &mut TestAppContext,
) {
    let project = hot_exit::project();
    hot_exit::init(false, cx);
    let (workbench, mut cx) = hot_exit::launch(&project, cx);
    let cx = &mut cx;
    let path = project.root.join("b.txt");
    std::fs::write(&path, TEXT).unwrap();
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(
        &workbench,
        (id, "s2"),
        &path,
        &[("one", "ONE"), ("six", "SIX")],
        cx,
    );
    let focused = cx.update(|window, cx| window.focused(cx));

    // Rejecting doesn't dirty, so opens nothing.
    let first = hunk(&workbench, &proposal, 0, cx);
    decide(&workbench, id, first, false, cx);
    assert!(editor_of(&workbench, &path, cx).is_none());

    let last = hunk(&workbench, &proposal, 1, cx);
    decide(&workbench, id, last, true, cx);
    let editor = editor_of(&workbench, &path, cx).expect("opened in a tab");
    let (text, dirty) = editor.read_with(cx, |editor, _| {
        let model = editor.model();
        (model.buffer().text().to_string(), model.is_dirty())
    });
    assert_eq!(text, TEXT.replace("six", "SIX"));
    assert!(dirty);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let active = pane.read_with(cx, |pane, _| pane.active_editor().cloned());
    assert_eq!(active, Some(editor.clone()), "shown in the active pane");
    let editor_focused =
        cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx));
    assert!(!editor_focused, "unfocused");
    assert_eq!(cx.update(|window, cx| window.focused(cx)), focused);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), TEXT, "not saved");

    hot_exit::wait(BACKUP_DELAY, cx);
    assert_eq!(backups(&project), [TEXT.replace("six", "SIX")]);
}

#[gpui::test]
fn closing_the_last_editor_after_discarding_edits_restores_hunks_over_them_stale(
    cx: &mut TestAppContext,
) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(
        &workbench,
        (id, "s2"),
        &path,
        &[("two", "TWO"), ("six", "SIX")],
        cx,
    );
    let editor = editor_of(&workbench, &path, cx).expect("open");
    assert_eq!(buffer_of(&editor, cx), proposal.borrow().buffer());
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.proposals().len()),
        1
    );
    // An edit beside the first hunk, then discarded.
    editor.update(cx, |editor, cx| {
        editor
            .model_mut()
            .buffer_mut()
            .edit([(3..3, "!")], Origin::User);
        cx.notify();
    });
    draw(cx);
    assert_eq!(
        statuses(&workbench, &proposal, cx),
        [HunkStatus::Pending, HunkStatus::Pending]
    );
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    drop(editor);
    run("workbench.close_tab", cx);
    assert!(cx.pending_prompt().is_some(), "the close prompt, as today");
    cx.simulate_prompt_answer("Discard");
    draw(cx);
    assert!(editor_of(&workbench, &path, cx).is_none(), "closed");
    let detached = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            workbench.lanes.read(cx).detached_keys().contains(&path)
        })
    };
    assert!(detached(cx), "the hunks are kept detached");
    assert_eq!(conflicts(&workbench, id, cx), 0);

    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open again");
    let text = editor.read_with(cx, |editor, _| editor.model().buffer().text().to_string());
    assert_eq!(text, TEXT, "the disk's text");
    let shown = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
    assert_eq!(shown.len(), 1, "the lane's hunks show again");
    assert!(
        Rc::ptr_eq(&shown[0], &proposal),
        "the proposal is made again in place"
    );
    assert_eq!(buffer_of(&editor, cx), proposal.borrow().buffer());
    assert_eq!(
        statuses(&workbench, &proposal, cx),
        [HunkStatus::Stale, HunkStatus::Pending]
    );
    assert_eq!(conflicts(&workbench, id, cx), 1);
    assert!(!detached(cx));
}

#[gpui::test]
fn an_editor_opened_on_a_lanes_file_takes_its_buffer_and_proposals(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("two", "TWO")], cx);
    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open");
    assert_eq!(buffer_of(&editor, cx), proposal.borrow().buffer());
    let shown = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
    assert!(shown.iter().any(|shown| Rc::ptr_eq(shown, &proposal)));
    // Accepted through the editor, the lane's hunk is decided.
    let accepted = hunk(&workbench, &proposal, 0, cx);
    editor.update(cx, |editor, cx| editor.accept_hunk(accepted, cx).unwrap());
    draw(cx);
    assert_eq!(statuses(&workbench, &proposal, cx), [HunkStatus::Accepted]);
}

#[gpui::test]
fn an_editorless_buffer_follows_the_disk_and_its_hunks_go_stale(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(
        &workbench,
        (id, "s2"),
        &path,
        &[("two", "TWO"), ("six", "SIX")],
        cx,
    );
    std::fs::write(&path, TEXT.replace("two", "zwei")).unwrap();
    fs_changed(&workbench, &path, cx);
    assert_eq!(
        statuses(&workbench, &proposal, cx),
        [HunkStatus::Stale, HunkStatus::Pending]
    );
    let buffer = proposal.borrow().buffer();
    let (text, dirty) = held_text(&workbench, buffer, cx).expect("held");
    assert_eq!(text, TEXT.replace("two", "zwei"));
    assert!(!dirty, "an editorless buffer is always clean");
    assert!(editors(&workbench, cx).is_empty());
}

/// One buffer, as a set.
struct One(fe_buffer::Buffer);

impl fe_editor::BufferSet for One {
    fn buffer_mut(&mut self, id: BufferId) -> Option<&mut fe_buffer::Buffer> {
        (self.0.id() == id).then_some(&mut self.0)
    }
}

#[gpui::test]
fn a_turns_file_whose_buffer_went_follows_the_one_the_lanes_load(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    // A turn proposed on a buffer of the file that has gone since.
    let mut gone = One(fe_buffer::Buffer::new(TEXT));
    let at = TEXT.find("two").unwrap();
    let proposal =
        ProposedChange::from_edits(gone.0.current(), [(at..at + 3, "TWO")], origin("s2"));
    let proposal = Rc::new(RefCell::new(proposal));
    let mut changeset = fe_editor::Changeset::new("turn", origin("s2"));
    changeset.add_file(path.clone(), gone.0.id(), proposal.clone());
    changeset.observe(&mut gone);
    drop(gone);

    let followed = workbench.update(cx, |workbench, cx| {
        let editors = workbench.open_editors(cx);
        let mut made = crate::ai_changes_buffers::Made::lending(workbench.lane_buffers(cx));
        crate::ai_changes_buffers::with_editors(&editors, &mut made, cx, |set| {
            changeset.follow(set, &path)
        })
    });
    assert_eq!(followed, Ok(()));
    let held = workbench.read_with(cx, |workbench, cx| {
        workbench
            .lane_buffers(cx)
            .borrow()
            .buffer(&super::key(&path))
    });
    let (buffer, _) = changeset.proposal(&path).unwrap();
    assert_eq!(
        held,
        Some(buffer),
        "loaded into the lanes' buffer for the file"
    );
    assert_eq!(statuses(&workbench, &proposal, cx), [HunkStatus::Pending]);
    assert!(editors(&workbench, cx).is_empty(), "no tab opened");
}

// --- Turns, accepting from the panel, and closing --------------------------------

/// Lane `id`'s turn proposing, on the one buffer of each of `files` (the
/// lanes'), its `(old, new)` edits: shown in the AI Changes panel if it's
/// lane 1's, kept in its work otherwise. Each file's proposal.
fn turn(
    workbench: &Entity<Workbench>,
    lane: (LaneId, &str),
    files: &[(&Path, &[(&str, &str)])],
    cx: &mut VisualTestContext,
) -> Vec<Rc<RefCell<ProposedChange>>> {
    turn_with_new(workbench, lane, files, &[], cx)
}

/// As [`turn`], the turn also proposing each of `new`, a new file's path
/// and text.
fn turn_with_new(
    workbench: &Entity<Workbench>,
    (id, session): (LaneId, &str),
    files: &[(&Path, &[(&str, &str)])],
    new: &[(&Path, &str)],
    cx: &mut VisualTestContext,
) -> Vec<Rc<RefCell<ProposedChange>>> {
    let mut changeset = fe_editor::Changeset::new(format!("{session}:0"), origin(session));
    for (path, text) in new {
        changeset.add_new_file(path.to_path_buf(), *text);
    }
    let mut proposals = Vec::new();
    // As a turn's changeset is made: each file's buffer loaded through the
    // lanes' (`BufferSet::load`).
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            let editors = workbench.file_editors(cx);
            let mut made = crate::ai_changes_buffers::Made::lending(workbench.lane_buffers(cx));
            crate::ai_changes_buffers::with_editors(&editors, &mut made, cx, |set| {
                use fe_editor::BufferSet as _;
                for (path, edits) in files {
                    let buffer = set.load(path).expect("the file reads");
                    let snapshot = set.buffer_mut(buffer).unwrap().current().clone();
                    let text = snapshot.text().to_string();
                    let edits = edits.iter().map(|(old, new)| {
                        let at = text.find(old).expect("the old text is there");
                        (at..at + old.len(), *new)
                    });
                    let proposal = ProposedChange::from_edits(&snapshot, edits, origin(session));
                    let proposal = Rc::new(RefCell::new(proposal));
                    changeset.add_file(path.to_path_buf(), buffer, proposal.clone());
                    proposals.push(proposal);
                }
            });
            crate::lanes::LaneStore::set_changeset(workbench, id, changeset, None, window, cx)
        })
    });
    draw(cx);
    proposals
}

/// The AI Changes panel's op `op`, or accepting the file `path` if given.
fn accept_in_panel(workbench: &Entity<Workbench>, path: Option<&Path>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| match path {
            Some(path) => workbench.decide_ai_file(path, true, window, cx),
            None => workbench.run_ai_changes_op(
                crate::ai_changes_panel::AiChangesOp::AcceptAll,
                window,
                cx,
            ),
        })
    });
    draw(cx);
}

fn text_and_dirty(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> (String, bool) {
    editor.read_with(cx, |editor, _| {
        let model = editor.model();
        (model.buffer().text().to_string(), model.is_dirty())
    })
}

#[gpui::test]
fn accepting_a_turns_file_or_all_of_it_opens_background_files_first(cx: &mut TestAppContext) {
    let project = hot_exit::project();
    hot_exit::init(false, cx);
    let (workbench, mut cx) = hot_exit::launch(&project, cx);
    let cx = &mut cx;
    let (b, c) = (project.root.join("b.txt"), project.root.join("c.txt"));
    for path in [&b, &c] {
        std::fs::write(path, TEXT).unwrap();
    }
    let chat = crate::lanes::chat_lane();
    turn(
        &workbench,
        (chat, "s1"),
        &[(&b, &[("two", "TWO")]), (&c, &[("six", "SIX")])],
        cx,
    );
    assert!(editors(&workbench, cx).is_empty(), "nothing opened yet");

    accept_in_panel(&workbench, Some(&b), cx);
    let editor = editor_of(&workbench, &b, cx).expect("Accept File opened it");
    assert_eq!(
        text_and_dirty(&editor, cx),
        (TEXT.replace("two", "TWO"), true)
    );
    assert!(
        editor_of(&workbench, &c, cx).is_none(),
        "only the file accepted"
    );

    accept_in_panel(&workbench, None, cx);
    let editor = editor_of(&workbench, &c, cx).expect("Accept All opened it");
    assert_eq!(
        text_and_dirty(&editor, cx),
        (TEXT.replace("six", "SIX"), true)
    );
    assert_eq!(
        editors(&workbench, cx).len(),
        2,
        "b.txt's tab isn't opened twice"
    );
    for path in [&b, &c] {
        assert_eq!(std::fs::read_to_string(path).unwrap(), TEXT, "not saved");
    }

    hot_exit::wait(BACKUP_DELAY, cx);
    let mut backed = backups(&project);
    backed.sort();
    assert_eq!(
        backed,
        [TEXT.replace("two", "TWO"), TEXT.replace("six", "SIX")]
    );
}

/// Closes `path`'s tab, discarding its unsaved edits.
fn close_discarding(workbench: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) {
    assert!(editor_of(workbench, path, cx).is_some(), "open");
    // Its tab made the active one.
    open_path(workbench, path, cx);
    run("workbench.close_tab", cx);
    if cx.pending_prompt().is_some() {
        cx.simulate_prompt_answer("Discard");
        draw(cx);
    }
    assert!(editor_of(workbench, path, cx).is_none(), "closed");
}

/// Types `!` just after the first `before` in `editor`, unsaved.
fn type_after(editor: &Entity<EditorView>, before: &str, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| {
        let at = editor
            .model()
            .buffer()
            .text()
            .to_string()
            .find(before)
            .unwrap()
            + before.len();
        editor
            .model_mut()
            .buffer_mut()
            .edit([(at..at, "!")], Origin::User);
        cx.notify();
    });
    draw(cx);
}

#[gpui::test]
fn a_turns_hunks_over_discarded_edits_come_back_stale_shown_or_kept(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (shown, kept) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&kept, TEXT).unwrap();
    for path in [&shown, &kept] {
        open_path(&workbench, path, cx);
    }
    let two = lane(&workbench, "s2", cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO"), ("six", "SIX")];
    let ours = turn(&workbench, (chat, "s1"), &[(&shown, edits)], cx);
    let theirs = turn(&workbench, (two, "s2"), &[(&kept, edits)], cx);
    for path in [&shown, &kept] {
        let editor = editor_of(&workbench, path, cx).unwrap();
        // An edit inside the first hunk's text, then discarded.
        type_after(&editor, "tw", cx);
        close_discarding(&workbench, path, cx);
    }

    for (path, proposals) in [(&shown, &ours), (&kept, &theirs)] {
        open_path(&workbench, path, cx);
        let editor = editor_of(&workbench, path, cx).expect("open again");
        assert_eq!(text_and_dirty(&editor, cx), (TEXT.into(), false));
        let buffer = buffer_of(&editor, cx);
        for proposal in proposals {
            assert_eq!(proposal.borrow().buffer(), buffer, "{path:?} follows");
            let shown = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
            assert!(
                shown.iter().any(|shown| Rc::ptr_eq(shown, proposal)),
                "{path:?} shows it"
            );
            assert_eq!(
                statuses(&workbench, proposal, cx),
                [HunkStatus::Stale, HunkStatus::Pending],
                "{path:?}"
            );
        }
    }
    assert_eq!(conflicts(&workbench, two, cx), 1);
}

#[gpui::test]
fn a_held_buffer_follows_its_editors_rename(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (old, new) = (dir.path().join("a.txt"), dir.path().join("moved.txt"));
    open_path(&workbench, &old, cx);
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &old, &[("two", "TWO")], cx);
    workbench.update(cx, |workbench, cx| {
        std::fs::rename(&old, &new).unwrap();
        workbench.follow_rename(&old, &new, cx);
        workbench.sync_lanes(cx);
    });
    draw(cx);
    let held = |path: &Path, cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            workbench
                .lane_buffers(cx)
                .borrow()
                .buffer(&super::key(path))
        })
    };
    assert_eq!(held(&new, cx), Some(proposal.borrow().buffer()));
    assert_eq!(held(&old, cx), None, "the old file's key went with it");

    // The old file made again is another file, with nothing on it.
    std::fs::write(&old, TEXT).unwrap();
    open_path(&workbench, &old, cx);
    let editor = editor_of(&workbench, &old, cx).expect("open");
    assert_ne!(buffer_of(&editor, cx), proposal.borrow().buffer());
    assert!(editor.read_with(cx, |editor, _| editor.proposals().is_empty()));
    let (buffer, _) = workbench
        .update(cx, |workbench, cx| workbench.lane_buffer(&old, cx))
        .unwrap();
    assert_eq!(buffer, buffer_of(&editor, cx));

    // Closed, the moved file's hunk is kept by its new name.
    close_discarding(&workbench, &new, cx);
    let detached =
        workbench.read_with(cx, |workbench, cx| workbench.lanes.read(cx).detached_keys());
    assert_eq!(detached, [new.clone()].into_iter().collect());
}

#[gpui::test]
fn another_panes_view_of_a_buffer_shows_the_lanes_proposals(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("two", "TWO")], cx);
    run("pane.split_right", cx);
    let views: Vec<_> = (editors(&workbench, cx).into_iter())
        .filter(|editor| buffer_of(editor, cx) == proposal.borrow().buffer())
        .collect();
    assert_eq!(views.len(), 2, "split");
    for view in views {
        let shown = view.read_with(cx, |view, _| view.proposals().to_vec());
        assert!(shown.iter().any(|shown| Rc::ptr_eq(shown, &proposal)));
    }
}

#[gpui::test]
fn detached_hunks_arriving_from_the_record_restore_onto_open_and_held_files(
    cx: &mut TestAppContext,
) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (open, held) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&held, TEXT).unwrap();
    open_path(&workbench, &open, cx);
    let id = lane(&workbench, "s2", cx);
    let other = lane(&workbench, "s3", cx);
    let theirs = propose(&workbench, (other, "s3"), &held, &[("six", "SIX")], cx);
    let held_buffer = theirs.borrow().buffer();
    // The record read back, after the file opened and the buffer was held.
    let base = fe_buffer::Buffer::new(TEXT);
    let at = TEXT.find("two").unwrap();
    let saved = ProposedChange::from_edits(base.current(), [(at..at + 3, "TWO")], origin("s2"));
    let change = crate::lane_record::PatchChange::detach(&saved, base.current()).unwrap();
    workbench.update(cx, |workbench, cx| {
        // An earlier lane's record: not one of the lanes here, whose own
        // work the store keeps as it is.
        let mut record = workbench.lane_record(cx);
        record.patches.clear();
        for lane in &mut record.lanes {
            if lane.id == id {
                lane.started = std::time::SystemTime::UNIX_EPOCH;
            }
        }
        let files = &mut record.patches.entry(id).or_default().files;
        for path in [&open, &held] {
            files.push(crate::lane_record::PatchFile {
                path: path.clone(),
                change: change.clone(),
            });
        }
        workbench
            .lanes
            .update(cx, |store, _| assert!(store.adopt_record(record)));
        workbench.sync_lanes(cx);
    });
    draw(cx);
    let editor = editor_of(&workbench, &open, cx).unwrap();
    let shown = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
    assert_eq!(shown.len(), 1, "restored onto the open file, and shown");
    assert_eq!(statuses(&workbench, &shown[0], cx), [HunkStatus::Pending]);
    let on_held = workbench.read_with(cx, |workbench, cx| {
        workbench.lanes.read(cx).proposals_on(held_buffer)
    });
    assert_eq!(on_held.len(), 2, "restored onto the held buffer");
    assert!(editor_of(&workbench, &held, cx).is_none());
    let detached =
        workbench.read_with(cx, |workbench, cx| workbench.lanes.read(cx).detached_keys());
    assert!(detached.is_empty(), "{detached:?}");
}

#[cfg(unix)]
#[gpui::test]
fn a_proposal_adopted_through_a_differently_named_symlink_comes_back(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (path, link) = (dir.path().join("a.txt"), dir.path().join("link.txt"));
    std::os::unix::fs::symlink(&path, &link).unwrap();
    open_path(&workbench, &link, cx);
    let id = lane(&workbench, "s2", cx);
    let editor = editor_of(&workbench, &link, cx).expect("open");
    let buffer = buffer_of(&editor, cx);
    // As Chat Apply adopts the open buffer's proposal, by its tab's path.
    let snapshot = editor.read_with(cx, |editor, _| editor.model().buffer().current().clone());
    let at = TEXT.find("two").unwrap();
    let proposal = ProposedChange::from_edits(&snapshot, [(at..at + 3, "TWO")], origin("s2"));
    let proposal = Rc::new(RefCell::new(proposal));
    workbench.update(cx, |workbench, cx| {
        (workbench.lanes).update(cx, |store, _| {
            store.adopt(id, buffer, Some(link.clone()), proposal.clone())
        });
        workbench.sync_lanes(cx);
    });
    editor.update(cx, |editor, cx| {
        editor.set_proposals(vec![proposal.clone()], cx)
    });
    drop(editor);
    close_discarding(&workbench, &link, cx);

    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open by its own name");
    let shown = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
    assert!(shown.iter().any(|shown| Rc::ptr_eq(shown, &proposal)));
    assert_eq!(statuses(&workbench, &proposal, cx), [HunkStatus::Pending]);
}

// --- Following the disk ------------------------------------------------------------

/// Holds (or lets go of) the reads of the workbench's disk checks.
fn hold_reads(workbench: &Entity<Workbench>, hold: bool, cx: &mut VisualTestContext) {
    workbench.update(cx, |workbench, _| match hold {
        true => workbench.disk_sync.test.hold_reads = true,
        false => workbench.disk_sync.test.release(),
    });
    draw(cx);
}

#[gpui::test]
fn watcher_batches_while_a_read_is_held_leave_the_newest_text(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("six", "SIX")], cx);
    let buffer = proposal.borrow().buffer();
    hold_reads(&workbench, true, cx);
    rewrite(&path, &TEXT.replace("one", "1"));
    fs_changed(&workbench, &path, cx);
    rewrite(&path, &TEXT.replace("one", "uno"));
    fs_changed(&workbench, &path, cx);
    hold_reads(&workbench, false, cx);
    let newest = TEXT.replace("one", "uno");
    assert_eq!(held_text(&workbench, buffer, cx), Some((newest, false)));
    assert_eq!(statuses(&workbench, &proposal, cx), [HunkStatus::Pending]);
}

#[gpui::test]
fn opening_a_held_file_while_its_read_is_held_shows_the_disks_text(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    propose(&workbench, (id, "s2"), &path, &[("six", "SIX")], cx);
    hold_reads(&workbench, true, cx);
    rewrite(&path, &TEXT.replace("one", "uno"));
    fs_changed(&workbench, &path, cx);
    open_path(&workbench, &path, cx);
    hold_reads(&workbench, false, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open");
    assert_eq!(
        text_and_dirty(&editor, cx),
        (TEXT.replace("one", "uno"), false)
    );
}

#[gpui::test]
fn an_editorless_buffer_is_checked_as_the_window_comes_back(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("two", "TWO")], cx);
    let buffer = proposal.borrow().buffer();
    // No batch names it.
    rewrite(&path, &TEXT.replace("two", "zwei"));
    cx.deactivate_window();
    draw(cx);
    cx.update(|window, _| window.activate_window());
    draw(cx);
    assert_eq!(
        held_text(&workbench, buffer, cx),
        Some((TEXT.replace("two", "zwei"), false))
    );
    assert_eq!(statuses(&workbench, &proposal, cx), [HunkStatus::Stale]);
}

#[cfg(unix)]
#[gpui::test]
fn a_batch_through_an_aliased_root_reaches_an_editorless_buffer(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("two", "TWO")], cx);
    let buffer = proposal.borrow().buffer();
    let links = tempfile::tempdir().unwrap();
    let alias = links.path().join("root");
    std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
    rewrite(&path, &TEXT.replace("two", "zwei"));
    fs_changed(&workbench, &alias.join("a.txt"), cx);
    assert_eq!(
        held_text(&workbench, buffer, cx),
        Some((TEXT.replace("two", "zwei"), false))
    );
}

#[gpui::test]
fn a_background_svg_opened_in_its_viewer_stays_editorless(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("b.svg");
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\"/></svg>\n";
    std::fs::write(&path, svg).unwrap();
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("width", "height")], cx);
    let buffer = proposal.borrow().buffer();
    open_path(&workbench, &path, cx);
    assert!(
        editor_of(&workbench, &path, cx).is_none(),
        "the image viewer"
    );
    assert_eq!(
        statuses(&workbench, &proposal, cx),
        [HunkStatus::Pending],
        "not detached"
    );

    rewrite(&path, &svg.replace("rect", "circle"));
    fs_changed(&workbench, &path, cx);
    assert_eq!(
        held_text(&workbench, buffer, cx),
        Some((svg.replace("rect", "circle"), false))
    );

    let only = hunk(&workbench, &proposal, 0, cx);
    decide(&workbench, id, only, true, cx);
    let editor = editor_of(&workbench, &path, cx).expect("accepting opened it as text");
    assert_eq!(buffer_of(&editor, cx), buffer);
    assert!(text_and_dirty(&editor, cx).1);
}

// --- Diff views ------------------------------------------------------------------

#[gpui::test]
fn a_diff_views_working_side_and_the_lanes_share_one_buffer(cx: &mut TestAppContext) {
    use crate::workbench::git_diff::git_diff_tests::{
        diff, fixture, open_head_diff, sides, window,
    };
    // A lane first, then the diff.
    let dir = fixture();
    // Canonical, as the editor's path is: macOS's temp folder is a link.
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (workbench, mut cx) = window(cx, &root, None);
    let cx = &mut cx;
    let path = root.join("a.rs");
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("line 5", "LINE 5")], cx);
    open_head_diff(&workbench, "a.rs", cx);
    let [_, right] = sides(&diff(&workbench, cx), cx);
    assert_eq!(buffer_of(&right, cx), proposal.borrow().buffer());

    // The diff first, then a lane, then a tab opened and closed.
    let other = lane(&workbench, "s3", cx);
    let theirs = propose(
        &workbench,
        (other, "s3"),
        &path,
        &[("line 7", "LINE 7")],
        cx,
    );
    assert_eq!(theirs.borrow().buffer(), buffer_of(&right, cx));
    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("a tab");
    assert_eq!(buffer_of(&editor, cx), buffer_of(&right, cx));
    drop(editor);
    close_discarding(&workbench, &path, cx);
    assert_eq!(
        statuses(&workbench, &theirs, cx),
        [HunkStatus::Pending],
        "the diff still shows it: nothing detached"
    );
}

/// Accepts or rejects hunk `ix` of `proposal` in `editor`, as its hunk
/// header's buttons do.
fn decide_in(
    editor: &Entity<EditorView>,
    proposal: &Rc<RefCell<ProposedChange>>,
    ix: usize,
    accept: bool,
    cx: &mut VisualTestContext,
) {
    editor.update(cx, |editor, cx| {
        let id = proposal.borrow().hunks(editor.model().buffer().current())[ix].id;
        match accept {
            true => editor.accept_hunk(id, cx).map(drop),
            false => editor.reject_hunk(id, cx),
        }
        .expect("decided")
    });
    draw(cx);
}

/// The counts of the turn the AI Changes panel shows.
fn shown_counts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> fe_editor::Counts {
    workbench.update(cx, |workbench, cx| {
        let editors = workbench.file_editors(cx);
        let state = workbench.ai_changes.as_mut().expect("a turn shows");
        crate::ai_changes_buffers::with_editors(&editors, &mut state.made, cx, |set| {
            state.changeset.summary(set).counts
        })
    })
}

/// Revert Turn, confirmed if it asks.
fn revert_turn(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_ai_changes_op(crate::ai_changes_panel::AiChangesOp::Revert, window, cx)
        })
    });
    draw(cx);
    assert!(cx.pending_prompt().is_some(), "edited since: it asks");
    cx.simulate_prompt_answer("Revert");
    draw(cx);
}

const THREE: &[(&str, &str)] = &[("two", "TWO"), ("four", "FOUR"), ("six", "SIX")];

#[gpui::test]
fn a_partly_accepted_turn_reopened_over_other_text_keeps_its_accepts_for_revert(
    cx: &mut TestAppContext,
) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let chat = crate::lanes::chat_lane();
    let ours = turn(&workbench, (chat, "s1"), &[(&path, THREE)], cx).remove(0);
    let editor = editor_of(&workbench, &path, cx).unwrap();
    decide_in(&editor, &ours, 0, true, cx);
    // The second hunk's text edited, so it can't be followed in place.
    type_after(&editor, "fo", cx);
    run("workbench.save_all", cx);
    let first = buffer_of(&editor, cx);
    drop(editor);
    close_discarding(&workbench, &path, cx);

    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open again");
    assert_ne!(buffer_of(&editor, cx), first, "a new buffer");
    assert_eq!(ours.borrow().buffer(), buffer_of(&editor, cx));
    assert_eq!(
        statuses(&workbench, &ours, cx),
        [HunkStatus::Accepted, HunkStatus::Stale, HunkStatus::Pending]
    );
    let counts = shown_counts(&workbench, cx);
    assert_eq!(
        (counts.accepted, counts.stale, counts.pending),
        (1, 1, 1),
        "the accept is counted, so Revert Turn has it"
    );
    assert_eq!(
        text_and_dirty(&editor, cx),
        ("one\nTWO\nthree\nfo!ur\nfive\nsix\nseven\n".into(), false)
    );

    revert_turn(&workbench, cx);
    assert_eq!(text_and_dirty(&editor, cx).0, TEXT);
    assert_eq!(shown_counts(&workbench, cx).accepted, 0);
}

#[gpui::test]
fn a_partly_accepted_turn_reopened_leaves_another_lanes_proposal_pending(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let two = lane(&workbench, "s2", cx);
    let theirs = propose(&workbench, (two, "s2"), &path, &[("seven", "SEVEN")], cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO"), ("four", "FOUR")];
    let ours = turn(&workbench, (chat, "s1"), &[(&path, edits)], cx).remove(0);
    let editor = editor_of(&workbench, &path, cx).unwrap();
    decide_in(&editor, &ours, 0, true, cx);
    run("workbench.save_all", cx);
    let first = buffer_of(&editor, cx);
    drop(editor);
    close_discarding(&workbench, &path, cx);

    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open again");
    let buffer = buffer_of(&editor, cx);
    assert_ne!(buffer, first, "a new buffer");
    for proposal in [&ours, &theirs] {
        assert_eq!(proposal.borrow().buffer(), buffer);
    }
    assert_eq!(
        statuses(&workbench, &ours, cx),
        [HunkStatus::Accepted, HunkStatus::Pending]
    );
    assert_eq!(
        statuses(&workbench, &theirs, cx),
        [HunkStatus::Pending],
        "putting the accept back and taking it again didn't move it"
    );
    assert_eq!(conflicts(&workbench, two, cx), 0);
    assert_eq!(
        text_and_dirty(&editor, cx).0,
        "one\nTWO\nthree\nfour\nfive\nsix\nseven\n"
    );
}

#[gpui::test]
fn a_set_aside_turns_rejection_and_staleness_survive_a_close(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (path, other) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&other, TEXT).unwrap();
    open_path(&workbench, &path, cx);
    let chat = crate::lanes::chat_lane();
    let kept = turn(&workbench, (chat, "s1"), &[(&path, THREE)], cx).remove(0);
    // A newer turn takes the panel; the first is kept in the lane's work.
    turn(&workbench, (chat, "s1"), &[(&other, &[("one", "ONE")])], cx);
    let editor = editor_of(&workbench, &path, cx).unwrap();
    decide_in(&editor, &kept, 0, false, cx);
    // Typed over and undone: stale for good.
    type_after(&editor, "fo", cx);
    editor.update(cx, |editor, cx| {
        editor.model_mut().buffer_mut().undo(|_| true).unwrap();
        cx.notify();
    });
    draw(cx);
    assert_eq!(
        statuses(&workbench, &kept, cx),
        [HunkStatus::Rejected, HunkStatus::Stale, HunkStatus::Pending]
    );
    let first = buffer_of(&editor, cx);
    drop(editor);
    close_discarding(&workbench, &path, cx);

    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open again");
    assert_ne!(buffer_of(&editor, cx), first, "a new buffer");
    assert_eq!(kept.borrow().buffer(), buffer_of(&editor, cx));
    assert_eq!(
        statuses(&workbench, &kept, cx),
        [HunkStatus::Rejected, HunkStatus::Stale, HunkStatus::Pending],
        "as decided and seen before it closed"
    );
    assert_eq!(conflicts(&workbench, chat, cx), 1);
}

#[gpui::test]
fn turns_follow_a_rename_and_a_save_as_past_a_close(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (old, moved) = (dir.path().join("a.txt"), dir.path().join("moved.txt"));
    let (saved, copy) = (dir.path().join("b.txt"), dir.path().join("copy.txt"));
    std::fs::write(&saved, TEXT).unwrap();
    for path in [&old, &saved] {
        open_path(&workbench, path, cx);
    }
    let two = lane(&workbench, "s2", cx);
    let kept = turn(&workbench, (two, "s2"), &[(&old, &[("two", "TWO")])], cx).remove(0);
    let chat = crate::lanes::chat_lane();
    let shown = turn(&workbench, (chat, "s1"), &[(&saved, &[("six", "SIX")])], cx).remove(0);
    workbench.update(cx, |workbench, cx| {
        std::fs::rename(&old, &moved).unwrap();
        workbench.follow_rename(&old, &moved, cx);
        workbench.sync_lanes(cx);
    });
    draw(cx);
    let editor = editor_of(&workbench, &saved, cx).unwrap();
    crate::open::save_as_tests::save_as(&workbench, &editor, &copy, cx);
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.model().path().map(Path::to_owned)),
        Some(copy.clone())
    );
    drop(editor);
    let first = [kept.borrow().buffer(), shown.borrow().buffer()];
    for path in [&moved, &copy] {
        close_discarding(&workbench, path, cx);
    }
    // The old names are other files, with nothing on them.
    std::fs::write(&old, TEXT).unwrap();
    for path in [&old, &saved] {
        open_path(&workbench, path, cx);
        let editor = editor_of(&workbench, path, cx).expect("open");
        assert!(
            editor.read_with(cx, |editor, _| editor.proposals().is_empty()),
            "{path:?}"
        );
        assert_ne!(kept.borrow().buffer(), buffer_of(&editor, cx));
        assert_ne!(shown.borrow().buffer(), buffer_of(&editor, cx));
    }

    for (path, proposal) in [(&moved, &kept), (&copy, &shown)] {
        open_path(&workbench, path, cx);
        let editor = editor_of(&workbench, path, cx).expect("open again");
        assert_eq!(
            proposal.borrow().buffer(),
            buffer_of(&editor, cx),
            "{path:?}"
        );
        assert!(!first.contains(&buffer_of(&editor, cx)), "a new buffer");
        let showing = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
        assert!(showing.iter().any(|showing| Rc::ptr_eq(showing, proposal)));
        assert_eq!(statuses(&workbench, proposal, cx), [HunkStatus::Pending]);
    }
    let named = workbench.read_with(cx, |workbench, _| {
        let state = workbench.ai_changes.as_ref().expect("a turn shows");
        state.changeset.proposal(&copy).is_some()
    });
    assert!(named, "the panel lists the file by its new name");
}

#[gpui::test]
fn a_turn_on_a_file_only_a_diff_shows_is_decided_and_reverted_there(cx: &mut TestAppContext) {
    use crate::workbench::git_diff::git_diff_tests::{
        diff, fixture, open_head_diff, sides, window,
    };
    let dir = fixture();
    let (workbench, mut cx) = window(cx, dir.path(), None);
    let cx = &mut cx;
    let path = dir.path().join("a.rs");
    open_head_diff(&workbench, "a.rs", cx);
    let [_, right] = sides(&diff(&workbench, cx), cx);
    let before = text_and_dirty(&right, cx).0;
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[
        ("line 4", "LINE 4"),
        ("line 7", "LINE 7"),
        ("line 8", "LINE 8"),
    ];
    let ours = turn(&workbench, (chat, "s1"), &[(&path, edits)], cx).remove(0);
    assert_eq!(
        ours.borrow().buffer(),
        buffer_of(&right, cx),
        "loaded from the diff"
    );
    let showing = right.read_with(cx, |right, _| right.proposals().to_vec());
    assert!(showing.iter().any(|showing| Rc::ptr_eq(showing, &ours)));

    decide_in(&right, &ours, 0, true, cx);
    assert!(
        editor_of(&workbench, &path, cx).is_some(),
        "the accept opened its tab"
    );
    decide_in(&right, &ours, 1, false, cx);
    // Typed inside the last hunk's text.
    type_after(&right, "7\nli", cx);
    let counts = shown_counts(&workbench, cx);
    assert_eq!((counts.accepted, counts.rejected, counts.stale), (1, 1, 1));
    assert_eq!(
        conflicts(&workbench, chat, cx),
        1,
        "its edit counted the lane"
    );

    revert_turn(&workbench, cx);
    assert_eq!(text_and_dirty(&right, cx).0, before, "the accept was filed");
}

#[gpui::test]
fn a_kept_turn_on_text_the_shown_turn_accepted_stays_pending_past_a_close(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO"), ("six", "SIX")];
    let shown = turn(&workbench, (chat, "s1"), &[(&path, edits)], cx).remove(0);
    let editor = editor_of(&workbench, &path, cx).unwrap();
    decide_in(&editor, &shown, 0, true, cx);
    // Another lane's turn, made after, on the text that accept wrote.
    let two = lane(&workbench, "s2", cx);
    let kept = turn(&workbench, (two, "s2"), &[(&path, &[("TW", "Tw")])], cx).remove(0);
    run("workbench.save_all", cx);
    let first = buffer_of(&editor, cx);
    drop(editor);
    close_discarding(&workbench, &path, cx);

    // A third lane needs the file: the lanes read it, and the kept turn
    // comes back on it before the shown one.
    let three = lane(&workbench, "s3", cx);
    let theirs = propose(&workbench, (three, "s3"), &path, &[("seven", "SEVEN")], cx);
    let buffer = theirs.borrow().buffer();
    assert_ne!(buffer, first, "a new buffer");
    for proposal in [&shown, &kept] {
        assert_eq!(proposal.borrow().buffer(), buffer);
    }
    assert_eq!(
        statuses(&workbench, &shown, cx),
        [HunkStatus::Accepted, HunkStatus::Pending]
    );
    assert_eq!(
        statuses(&workbench, &kept, cx),
        [HunkStatus::Pending],
        "the shown turn's accept came back without moving it"
    );
    assert_eq!(conflicts(&workbench, two, cx), 0);
}

#[gpui::test]
fn an_accept_edited_before_a_close_is_still_the_turns_to_revert(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO"), ("six", "SIX")];
    let ours = turn(&workbench, (chat, "s1"), &[(&path, edits)], cx).remove(0);
    let editor = editor_of(&workbench, &path, cx).unwrap();
    decide_in(&editor, &ours, 0, true, cx);
    // The accepted text edited, then saved.
    type_after(&editor, "TW", cx);
    run("workbench.save_all", cx);
    let first = buffer_of(&editor, cx);
    drop(editor);
    close_discarding(&workbench, &path, cx);

    open_path(&workbench, &path, cx);
    let editor = editor_of(&workbench, &path, cx).expect("open again");
    assert_ne!(buffer_of(&editor, cx), first, "a new buffer");
    assert_eq!(
        statuses(&workbench, &ours, cx),
        [HunkStatus::Accepted, HunkStatus::Pending]
    );
    let counts = shown_counts(&workbench, cx);
    assert_eq!((counts.accepted, counts.pending), (1, 1));
    revert_turn(&workbench, cx);
    assert_eq!(text_and_dirty(&editor, cx).0, TEXT);
}

#[gpui::test]
fn a_large_files_viewer_made_an_editor_takes_the_lanes_buffer(cx: &mut TestAppContext) {
    let dir = project();
    let path = dir.path().join("a.txt");
    // Large, so it opens in a viewer.
    crate::loader::test_support::lower_threshold(dir.path(), TEXT.len() as u64 - 1, false);
    let (workbench, cx) = opened(cx, dir.path());
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path.clone(), window, cx)));
    draw(cx);
    let viewer = pane
        .read_with(cx, |pane, _| pane.tabs()[0].viewer().cloned())
        .expect("a viewer");
    // A lane proposes on it then: the lanes read it.
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(&workbench, (id, "s2"), &path, &[("two", "TWO")], cx);
    assert!(editor_of(&workbench, &path, cx).is_none());

    viewer.update(cx, |_, cx| cx.emit(fe_gpui::FileViewerEvent::EditRequested));
    draw(cx);
    let editor = editor_of(&workbench, &path, cx).expect("an editor in its place");
    assert_eq!(buffer_of(&editor, cx), proposal.borrow().buffer());
    let shown = editor.read_with(cx, |editor, _| editor.proposals().to_vec());
    assert!(shown.iter().any(|shown| Rc::ptr_eq(shown, &proposal)));
}

#[gpui::test]
fn revert_turn_on_a_file_only_the_lanes_hold_opens_its_tab_first(cx: &mut TestAppContext) {
    let project = hot_exit::project();
    hot_exit::init(false, cx);
    let (workbench, mut cx) = hot_exit::launch(&project, cx);
    let cx = &mut cx;
    let b = project.root.join("b.txt");
    std::fs::write(&b, TEXT).unwrap();
    let chat = crate::lanes::chat_lane();
    turn(&workbench, (chat, "s1"), &[(&b, &[("two", "TWO")])], cx);
    accept_in_panel(&workbench, Some(&b), cx);
    run("workbench.save_all", cx);
    close_discarding(&workbench, &b, cx);
    // Another lane needs the file: the turn's accept comes back on the
    // buffer the lanes read, which no editor shows.
    let two = lane(&workbench, "s2", cx);
    propose(&workbench, (two, "s2"), &b, &[("six", "SIX")], cx);
    assert!(editor_of(&workbench, &b, cx).is_none());
    assert_eq!(shown_counts(&workbench, cx).accepted, 1);

    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_ai_changes_op(crate::ai_changes_panel::AiChangesOp::Revert, window, cx)
        })
    });
    draw(cx);
    if cx.pending_prompt().is_some() {
        cx.simulate_prompt_answer("Revert");
        draw(cx);
    }
    let editor = editor_of(&workbench, &b, cx).expect("Revert Turn opened it");
    assert_eq!(text_and_dirty(&editor, cx), (TEXT.into(), true));
    let editor_focused =
        cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx));
    assert!(!editor_focused, "unfocused");
    hot_exit::wait(BACKUP_DELAY, cx);
    assert_eq!(backups(&project), [TEXT.to_owned()]);
}

#[gpui::test]
fn save_as_over_another_file_a_turn_proposed_to_is_refused(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&b, TEXT).unwrap();
    open_path(&workbench, &a, cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO")];
    let proposals = turn(&workbench, (chat, "s1"), &[(&a, edits), (&b, edits)], cx);
    assert!(
        editor_of(&workbench, &b, cx).is_none(),
        "b.txt only the lanes hold"
    );

    let editor = editor_of(&workbench, &a, cx).unwrap();
    crate::open::save_as_tests::save_as(&workbench, &editor, &b, cx);
    draw(cx);
    let (question, _) = cx.pending_prompt().expect("refused");
    assert!(question.contains("b.txt"), "{question}");
    cx.simulate_prompt_answer("OK");
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.model().path().map(Path::to_owned)),
        Some(a.clone())
    );
    assert_eq!(std::fs::read_to_string(&b).unwrap(), TEXT, "not written");

    // Each file's hunks stay its own past a close and a reopen.
    drop(editor);
    close_discarding(&workbench, &a, cx);
    for (path, proposal) in [(&a, &proposals[0]), (&b, &proposals[1])] {
        open_path(&workbench, path, cx);
        let editor = editor_of(&workbench, path, cx).expect("open");
        assert_eq!(
            proposal.borrow().buffer(),
            buffer_of(&editor, cx),
            "{path:?}"
        );
        assert_eq!(statuses(&workbench, proposal, cx), [HunkStatus::Pending]);
    }
}

#[gpui::test]
fn a_loose_proposal_partly_accepted_keeps_its_accept_past_a_close(cx: &mut TestAppContext) {
    use fe_editor::lane::LaneState;
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    open_path(&workbench, &path, cx);
    let id = lane(&workbench, "s2", cx);
    let proposal = propose(
        &workbench,
        (id, "s2"),
        &path,
        &[("two", "TWO"), ("six", "SIX")],
        cx,
    );
    workbench.update(cx, |workbench, cx| {
        workbench.lane_turn(id, fe_editor::lane::LaneEvent::TurnEnded, cx)
    });
    decide(&workbench, id, hunk(&workbench, &proposal, 0, cx), true, cx);
    run("workbench.save_all", cx);
    let first = proposal.borrow().buffer();
    close_discarding(&workbench, &path, cx);

    open_path(&workbench, &path, cx);
    assert_ne!(proposal.borrow().buffer(), first, "a new buffer");
    assert_eq!(
        statuses(&workbench, &proposal, cx),
        [HunkStatus::Accepted, HunkStatus::Pending]
    );
    decide(
        &workbench,
        id,
        hunk(&workbench, &proposal, 1, cx),
        false,
        cx,
    );
    let (state, written) = workbench.read_with(cx, |workbench, cx| {
        let store = workbench.lanes.read(cx);
        (store.lane(id).unwrap().state, store.written_files())
    });
    assert_eq!(state, LaneState::Accepted, "what it wrote is still its");
    assert!(
        written.values().any(|lanes| lanes.contains(&id)),
        "{written:?}"
    );
}

#[gpui::test]
fn opening_a_held_file_while_its_watcher_match_runs_shows_the_disks_text(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let path = dir.path().join("a.txt");
    let id = lane(&workbench, "s2", cx);
    propose(&workbench, (id, "s2"), &path, &[("six", "SIX")], cx);
    rewrite(&path, &TEXT.replace("one", "uno"));
    // The batch's paths are matched in the background; the file opens,
    // taking the lanes' buffer, before that's done.
    let changes = [FsChange::Path(path.clone())];
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.disk_fs_changed(&changes, window, cx)
        });
        pane.update(cx, |pane, cx| pane.open(path.clone(), window, cx));
    });
    draw(cx);
    let editor = editor_of(&workbench, &path, cx).expect("open");
    assert_eq!(
        text_and_dirty(&editor, cx),
        (TEXT.replace("one", "uno"), false)
    );
}

#[gpui::test]
fn accepting_and_reverting_on_a_file_only_a_diff_shows_open_its_tab_first(cx: &mut TestAppContext) {
    use crate::workbench::git_diff::git_diff_tests::{git, open_head_diff};
    let project = hot_exit::project();
    let a = project.root.join("a.txt");
    std::fs::write(&a, TEXT).unwrap();
    git(&project.root, &["init", "-q"]);
    git(&project.root, &["add", "."]);
    git(&project.root, &["commit", "-q", "-m", "init"]);
    hot_exit::init(false, cx);
    let (workbench, mut cx) = hot_exit::launch(&project, cx);
    let cx = &mut cx;
    // Git reads a root only once it's trusted.
    crate::tests::trust(&workbench, cx);
    open_head_diff(&workbench, "a.txt", cx);
    let chat = crate::lanes::chat_lane();
    turn(&workbench, (chat, "s1"), &[(&a, &[("two", "TWO")])], cx);
    assert!(
        editor_of(&workbench, &a, cx).is_none(),
        "only the diff shows it"
    );

    // The diff's working side isn't backed up: a tab has the accept.
    accept_in_panel(&workbench, Some(&a), cx);
    let editor = editor_of(&workbench, &a, cx).expect("Accept File opened it");
    assert_eq!(
        text_and_dirty(&editor, cx),
        (TEXT.replace("two", "TWO"), true)
    );
    hot_exit::wait(BACKUP_DELAY, cx);
    assert_eq!(backups(&project), [TEXT.replace("two", "TWO")]);
    run("workbench.save_all", cx);
    drop(editor);
    close_discarding(&workbench, &a, cx);

    // And the revert.
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_ai_changes_op(crate::ai_changes_panel::AiChangesOp::Revert, window, cx)
        })
    });
    draw(cx);
    if cx.pending_prompt().is_some() {
        cx.simulate_prompt_answer("Revert");
        draw(cx);
    }
    let editor = editor_of(&workbench, &a, cx).expect("Revert Turn opened it");
    assert_eq!(text_and_dirty(&editor, cx), (TEXT.into(), true));
    hot_exit::wait(BACKUP_DELAY, cx);
    assert_eq!(backups(&project), [TEXT.to_owned()]);
}

#[gpui::test]
fn save_as_over_a_new_file_a_turn_proposes_is_refused(cx: &mut TestAppContext) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    open_path(&workbench, &a, cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO")];
    let ours = turn_with_new(
        &workbench,
        (chat, "s1"),
        &[(&a, edits)],
        &[(&b, "new\n")],
        cx,
    );

    let editor = editor_of(&workbench, &a, cx).unwrap();
    crate::open::save_as_tests::save_as(&workbench, &editor, &b, cx);
    draw(cx);
    let (question, _) = cx.pending_prompt().expect("refused");
    assert!(question.contains("b.txt"), "{question}");
    cx.simulate_prompt_answer("OK");
    draw(cx);
    assert!(!b.exists(), "not written");

    // a.txt's hunk stays a.txt's past a close and a reopen.
    drop(editor);
    close_discarding(&workbench, &a, cx);
    open_path(&workbench, &a, cx);
    let editor = editor_of(&workbench, &a, cx).expect("open");
    assert_eq!(ours[0].borrow().buffer(), buffer_of(&editor, cx));
    assert_eq!(statuses(&workbench, &ours[0], cx), [HunkStatus::Pending]);
}

/// The counts the AI Changes panel lists for the turn it shows.
fn listed_counts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> fe_editor::Counts {
    let panel = workbench.update(cx, |workbench, cx| workbench.ai_changes_panel(cx));
    panel.read_with(cx, |panel, _| panel.listed().summary.counts)
}

#[gpui::test]
fn the_panel_lists_a_background_files_hunks_as_the_disk_and_a_restore_leave_them(
    cx: &mut TestAppContext,
) {
    let dir = project();
    let (workbench, cx) = opened(cx, dir.path());
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&b, TEXT).unwrap();
    open_path(&workbench, &b, cx);
    let chat = crate::lanes::chat_lane();
    let edits: &[(&str, &str)] = &[("two", "TWO")];
    turn(&workbench, (chat, "s1"), &[(&a, edits), (&b, edits)], cx);
    let counts = listed_counts(&workbench, cx);
    assert_eq!((counts.pending, counts.stale), (2, 0));

    // a.txt, which no editor shows, changed on disk under its hunk.
    rewrite(&a, &TEXT.replace("two", "deux"));
    fs_changed(&workbench, &a, cx);
    let counts = listed_counts(&workbench, cx);
    assert_eq!((counts.pending, counts.stale), (1, 1), "a.txt's went stale");

    // b.txt closed, changed on disk, then read by a lane, no editor of it.
    close_discarding(&workbench, &b, cx);
    rewrite(&b, &TEXT.replace("two", "deux"));
    let two = lane(&workbench, "s2", cx);
    propose(&workbench, (two, "s2"), &b, &[("six", "SIX")], cx);
    assert!(editor_of(&workbench, &b, cx).is_none());
    let counts = listed_counts(&workbench, cx);
    assert_eq!(
        (counts.pending, counts.stale),
        (0, 2),
        "b.txt's came back stale"
    );
}

/// The working side of the diff view showing `path`.
fn diff_side(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    workbench.read_with(cx, |workbench, cx| {
        let tabs = workbench.open_editors(cx);
        (workbench.file_editors(cx).into_iter())
            .find(|editor| !tabs.contains(editor) && editor.read(cx).model().path() == Some(path))
            .expect("a diff's working side")
    })
}

#[gpui::test]
fn accepting_in_a_diffs_working_side_opens_the_files_tab(cx: &mut TestAppContext) {
    use crate::workbench::git_diff::git_diff_tests::{git, open_head_diff};
    let project = hot_exit::project();
    let (a, b) = (project.root.join("a.txt"), project.root.join("b.txt"));
    for path in [&a, &b] {
        std::fs::write(path, TEXT).unwrap();
    }
    git(&project.root, &["init", "-q"]);
    git(&project.root, &["add", "."]);
    git(&project.root, &["commit", "-q", "-m", "init"]);
    hot_exit::init(false, cx);
    let (workbench, mut cx) = hot_exit::launch(&project, cx);
    let cx = &mut cx;
    // Git reads a root only once it's trusted.
    crate::tests::trust(&workbench, cx);
    for name in ["a.txt", "b.txt"] {
        open_head_diff(&workbench, name, cx);
    }
    // A lane's proposal made outside a turn on a.txt, a turn's on b.txt.
    let two = lane(&workbench, "s2", cx);
    let loose = propose(&workbench, (two, "s2"), &a, &[("two", "TWO")], cx);
    let chat = crate::lanes::chat_lane();
    let ours = turn(&workbench, (chat, "s1"), &[(&b, &[("six", "SIX")])], cx).remove(0);
    for path in [&a, &b] {
        assert!(
            editor_of(&workbench, path, cx).is_none(),
            "only the diff shows it"
        );
    }

    for (path, proposal, text) in [
        (&a, &loose, TEXT.replace("two", "TWO")),
        (&b, &ours, TEXT.replace("six", "SIX")),
    ] {
        let side = diff_side(&workbench, path, cx);
        decide_in(&side, proposal, 0, true, cx);
        let editor = editor_of(&workbench, path, cx).expect("its tab opened");
        assert_eq!(text_and_dirty(&editor, cx), (text, true));
        let editor_focused =
            cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx));
        assert!(!editor_focused, "unfocused");
    }
    hot_exit::wait(BACKUP_DELAY, cx);
    let mut backed = backups(&project);
    backed.sort();
    assert_eq!(
        backed,
        [TEXT.replace("two", "TWO"), TEXT.replace("six", "SIX")]
    );
}
