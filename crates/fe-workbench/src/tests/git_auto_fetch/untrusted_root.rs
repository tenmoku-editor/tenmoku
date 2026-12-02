//! A folder that ships its own `.git/` is its author's to configure: its
//! `.git/config` may name a filter driver that git runs to compare a file,
//! so nothing git reads or runs in a root until it's trusted (T787).

use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorView, commands::RunCommand, set_vim_enabled};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{git, test_watches};
use crate::{
    GitPanel, PickerDelegate as _, Workbench,
    tests::{draw, open_root, toasts, trust},
};

const OFF: &str = "Git is off until you trust this folder";
const TRUST_IT: &str = "Trust this folder to use git in it";

/// Runs workbench command `id`, then lets it land.
fn dispatch(id: &str, cx: &mut VisualTestContext) {
    let run = RunCommand(
        Invocation::of(id)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// A repository at `root` with `a.txt` committed, every file given filter
/// `x`, whose clean command touches `marker`, and `a.txt` rewritten with
/// its same bytes and a later modified time, so a status read has to run
/// the filter to compare it.
fn booby_trapped(root: &Path, marker: &Path) {
    fs::create_dir(root).unwrap();
    git(root, &["init", "-q"]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-q", "-m", "a"]);
    fs::write(root.join(".gitattributes"), "* filter=x\n").unwrap();
    git(root, &["add", ".gitattributes"]);
    git(root, &["commit", "-q", "-m", "attributes"]);
    let clean = format!("sh -c 'touch {}; cat'", marker.display());
    git(root, &["config", "filter.x.clean", &clean]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    let later = SystemTime::now() + Duration::from_secs(60);
    let file = fs::File::options().write(true).open(root.join("a.txt"));
    file.unwrap().set_modified(later).unwrap();
    fs::write(root.join("b.txt"), "two\n").unwrap();
}

#[gpui::test]
fn an_untrusted_root_reads_no_git_and_starts_no_background_fetch(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let (root, marker) = (base.join("work"), base.join("ran"));
    booby_trapped(&root, &marker);
    let repository = dunce::canonicalize(root.join(".git")).unwrap();

    let (workbench, cx) = open_root(cx, &root);
    dispatch("git.refresh", cx);
    assert!(!marker.exists());
    let runs = workbench.read_with(cx, |workbench, cx| workbench.git().read(cx).runs());
    assert_eq!(runs, (0, (0, 0)), "no status is read");
    let watches = cx.update(|_, cx| test_watches(&repository, cx));
    assert_eq!(watches, 0, "no background fetch is held");

    // Trusted, it's read at once: the filter runs, as git would run it.
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    assert!(marker.exists(), "the status ran the folder's filter");
    let runs = workbench.read_with(cx, |workbench, cx| workbench.git().read(cx).runs());
    assert!(runs.1.0 >= 1, "the status is read: {runs:?}");
    let changes = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).changes().clone()
    });
    let listed: Vec<String> = changes.read_with(cx, |changes, _| {
        (changes.statuses())
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(listed, ["b.txt"]);
    assert_eq!(cx.update(|_, cx| test_watches(&repository, cx)), 1);
}

/// A repository at `root` with `a.txt` committed, then changed.
fn changed(root: &Path) {
    fs::create_dir(root).unwrap();
    git(root, &["init", "-q"]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-q", "-m", "a"]);
    fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
}

fn changes(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<GitPanel> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).changes().clone()
    })
}

/// What the Changes panel lists, and what it says in place of the list.
fn listed(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> (Vec<String>, Option<String>) {
    let changes = changes(workbench, cx);
    changes.read_with(cx, |changes, _| {
        let listed = (changes.statuses())
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .collect();
        (listed, changes.message_text())
    })
}

/// Opens `path` in the active pane, focused: its editor.
fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    cx.update(|window, _| window.activate_window());
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    let editor = editor.expect("an editor is active");
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
    editor
}

/// Whether `editor` has rows changed against a diff base: its change bars.
fn has_bars(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    editor.read_with(cx, |editor, _| !editor.model().row_changes().is_empty())
}

/// Whether the tree drew `a.txt`'s row in a git status's colour.
fn tree_coloured(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    draw(cx);
    let drawn = panel.read_with(cx, |panel, _| panel.drawn_status());
    let row = drawn.into_iter().rev().find(|(name, _)| name == "a.txt");
    row.expect("a.txt drawn").1.0.is_some()
}

#[gpui::test]
fn the_changes_panel_says_git_is_off_until_the_root_is_trusted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    changed(&root);
    let repository = dunce::canonicalize(root.join(".git")).unwrap();
    let (workbench, cx) = open_root(cx, &root);
    let editor = open(&workbench, &root.join("a.txt"), cx);
    draw(cx);
    assert_eq!(listed(&workbench, cx), (vec![], Some(OFF.to_owned())));
    let sync = changes(&workbench, cx).read_with(cx, |changes, cx| changes.sync_header(cx));
    assert!(sync.is_none(), "no sync header");
    assert!(!has_bars(&editor, cx), "no change bars");
    let branch = workbench.read_with(cx, |workbench, _| workbench.title_branch.clone());
    assert_eq!(branch, None, "no branch item");

    // Trusted, it's read at once.
    trust(&workbench, cx);
    assert_eq!(listed(&workbench, cx), (vec!["a.txt".to_owned()], None));
    assert!(has_bars(&editor, cx), "the change bars show");
    let branch = workbench.read_with(cx, |workbench, _| workbench.title_branch.clone());
    assert!(branch.is_some(), "the branch item shows");
    assert_eq!(cx.update(|_, cx| test_watches(&repository, cx)), 1);
    assert!(tree_coloured(&workbench, cx), "the tree shows the status");

    // Untrusted, it all goes again.
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
    draw(cx);
    assert_eq!(listed(&workbench, cx), (vec![], Some(OFF.to_owned())));
    assert!(!has_bars(&editor, cx), "the change bars go");
    let branch = workbench.read_with(cx, |workbench, _| workbench.title_branch.clone());
    assert_eq!(branch, None, "the branch item goes");
    assert_eq!(cx.update(|_, cx| test_watches(&repository, cx)), 0);
    assert!(!tree_coloured(&workbench, cx), "the tree shows no status");
    let runs = workbench.read_with(cx, |workbench, cx| workbench.git().read(cx).runs());
    dispatch("git.refresh", cx);
    let after = workbench.read_with(cx, |workbench, cx| workbench.git().read(cx).runs());
    assert_eq!(after, runs, "a refresh reads nothing");
}

#[gpui::test]
fn a_git_command_in_an_untrusted_root_asks_to_trust_it_and_runs_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    changed(&root);
    let (workbench, cx) = open_root(cx, &root);
    let editor = open(&workbench, &root.join("a.txt"), cx);

    // From the palette or a key: a toast.
    dispatch("git.stash", cx);
    assert!(toasts(&workbench, cx).contains(&TRUST_IT.to_owned()));
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(git(&root, &["stash", "list"]), "", "nothing was stashed");

    // On the vim line: its error.
    cx.update(|_, cx| set_vim_enabled(cx, true));
    draw(cx);
    cx.simulate_keystrokes(":");
    cx.simulate_input("Gwrite");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let message = editor.read_with(cx, |editor, _| {
        (editor.vim_state()).and_then(|vim| vim.message().map(str::to_owned))
    });
    assert_eq!(message.as_deref(), Some(TRUST_IT));
    assert_eq!(
        git(&root, &["diff", "--cached", "--name-only"]),
        "",
        "nothing was staged"
    );

    // Go to Tracked File says so in place of its list.
    dispatch("git.show_files", cx);
    let (labels, status) = workbench.read_with(cx, |workbench, cx| {
        let picker = workbench.git_files_picker(cx).expect("the picker shows");
        let picker = picker.read(cx);
        (picker.delegate.labels(), picker.delegate.status())
    });
    assert_eq!(labels, Vec::<String>::new());
    assert_eq!(status.as_deref(), Some(TRUST_IT));
}

/// Untrusts the root, then draws.
fn untrust(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
    draw(cx);
}

/// Go to Tracked File's rows and what it says in place of them, if it
/// shows.
fn tracked(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<(Vec<String>, Option<String>)> {
    workbench.read_with(cx, |workbench, cx| {
        let picker = workbench.git_files_picker(cx)?;
        let picker = picker.read(cx);
        let status = picker.delegate.status().map(|status| status.to_string());
        Some((picker.delegate.labels(), status))
    })
}

#[gpui::test]
fn what_was_open_runs_no_git_once_the_root_is_untrusted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    changed(&root);
    git(&root, &["branch", "feat"]);
    let head = || git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let before = head();
    let (workbench, cx) = open_root(cx, &root);
    open(&workbench, &root.join("a.txt"), cx);

    // The branch picker, open since before: picking a branch switches
    // nothing.
    trust(&workbench, cx);
    dispatch("git.switch_branch", cx);
    untrust(&workbench, cx);
    cx.simulate_input("feat");
    draw(cx);
    cx.simulate_keystrokes("ctrl-n enter");
    draw(cx);
    assert_eq!(head(), before, "no branch switched");

    // Go to Tracked File, open since before: its list goes, and comes back
    // once the root's trusted again.
    trust(&workbench, cx);
    dispatch("git.show_files", cx);
    let listing = Some((vec!["a.txt".to_owned()], Some("1 file".to_owned())));
    assert_eq!(tracked(&workbench, cx), listing);
    untrust(&workbench, cx);
    let untrusted = Some((Vec::new(), Some(TRUST_IT.to_owned())));
    assert_eq!(tracked(&workbench, cx), untrusted);
    trust(&workbench, cx);
    assert_eq!(tracked(&workbench, cx), listing);

    // Untrusted as it starts listing: it lists nothing.
    let run = RunCommand(
        Invocation::of("git.show_files")
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(run), cx);
        workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
    });
    draw(cx);
    assert_eq!(tracked(&workbench, cx), untrusted);
}

/// Lets the caret rest and any blame land.
fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(2));
    draw(cx);
}

/// The after-line texts `editor` shows: line blame's.
fn blamed(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    editor.read_with(cx, |editor, _| {
        let model = editor.model();
        (model.decorations(0..model.text().len()).into_iter())
            .filter_map(|decoration| match decoration.kind {
                fe_editor::decorations::DecorationKind::AfterLine(label) => Some(label.to_string()),
                _ => None,
            })
            .collect()
    })
}

/// Whether `editor` shows blame annotations in its gutter.
fn annotated(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    editor.read_with(cx, |editor, _| editor.gutter_annotations().is_some())
}

/// The Git Log's commits' summaries, and what it says in place of them.
fn log(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (Vec<String>, Option<String>) {
    draw(cx);
    let listing = workbench.read_with(cx, |workbench, cx| workbench.git_log_listing(cx));
    listing.expect("the dock has its Git Log")
}

#[gpui::test]
fn blame_and_the_git_log_read_nothing_once_the_root_is_untrusted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    changed(&root);
    let (workbench, cx) = open_root(cx, &root);
    let editor = open(&workbench, &root.join("a.txt"), cx);

    // The Git Log, shown by its tab, lists nothing until it's trusted.
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_dock_op(crate::dock::DockOp::ShowGitLog, window, cx)
        })
    });
    assert_eq!(log(&workbench, cx), (vec![], Some(TRUST_IT.to_owned())));
    trust(&workbench, cx);
    let (commits, message) = log(&workbench, cx);
    assert_eq!((commits.len(), message), (1, None), "{commits:?}");

    dispatch("git.toggle_line_blame", cx);
    dispatch("git.toggle_blame_annotations", cx);
    settle(cx);
    assert_eq!(blamed(&editor, cx).len(), 1, "the caret row's blame shows");
    assert!(annotated(&editor, cx), "the annotations show");

    // Untrusted: they all go, and stay gone as the caret moves.
    untrust(&workbench, cx);
    settle(cx);
    assert_eq!(blamed(&editor, cx), Vec::<String>::new());
    assert!(!annotated(&editor, cx), "the annotations go");
    assert_eq!(log(&workbench, cx), (vec![], Some(TRUST_IT.to_owned())));
    cx.simulate_keystrokes("down");
    settle(cx);
    assert_eq!(blamed(&editor, cx), Vec::<String>::new());

    // Trusted again: line blame, still on, and the Git Log read again.
    trust(&workbench, cx);
    settle(cx);
    assert_eq!(blamed(&editor, cx).len(), 1, "line blame shows again");
    let (commits, message) = log(&workbench, cx);
    assert_eq!((commits.len(), message), (1, None), "{commits:?}");
}

/// Whether a toast asks to trust the folder; the toasts go.
fn asked_to_trust(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    let asked = toasts(workbench, cx).contains(&TRUST_IT.to_owned());
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    cx.update(|_, cx| layer.update(cx, |layer, cx| layer.dismiss_all(cx)));
    asked
}

#[gpui::test]
fn answers_and_queued_work_run_no_git_once_the_root_is_untrusted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    changed(&root);
    let a = || fs::read_to_string(root.join("a.txt")).unwrap();
    let (workbench, cx) = open_root(cx, &root);
    open(&workbench, &root.join("a.txt"), cx);

    // The stash message's picker, open since before: it stashes nothing.
    trust(&workbench, cx);
    dispatch("git.stash", cx);
    untrust(&workbench, cx);
    cx.simulate_input("wip");
    draw(cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(git(&root, &["stash", "list"]), "", "nothing was stashed");
    assert_eq!(a(), "one\ntwo\n");
    assert!(asked_to_trust(&workbench, cx));

    // The discard question, answered since: it discards nothing.
    trust(&workbench, cx);
    dispatch("git.discard_file", cx);
    assert!(cx.has_pending_prompt(), "it asks whether to discard");
    untrust(&workbench, cx);
    cx.simulate_prompt_answer("Discard File");
    draw(cx);
    assert_eq!(a(), "one\ntwo\n", "nothing was discarded");
    assert!(asked_to_trust(&workbench, cx));

    // Staging queued behind other git work, untrusted before its turn
    // comes: it stages nothing.
    trust(&workbench, cx);
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    dispatch("git.stage_file", cx);
    assert_eq!(cx.update(|_, cx| Workbench::git_work_held(cx)), 1);
    untrust(&workbench, cx);
    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(cx);
    let staged = git(&root, &["diff", "--cached", "--name-only"]);
    assert_eq!(staged, "", "nothing was staged");
    assert!(asked_to_trust(&workbench, cx));
}

#[gpui::test]
fn changes_move_only_in_a_diff_of_no_repository_while_untrusted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let root = base.join("work");
    changed(&root);
    let (workbench, cx) = open_root(cx, &root);
    let editor = open(&workbench, &root.join("a.txt"), cx);

    // In the file's tab, the next change is git's.
    dispatch("git.next_change", cx);
    assert!(asked_to_trust(&workbench, cx));

    // Compared with its saved text: its hunks are the diff's own.
    editor.update(cx, |editor, cx| {
        let edits = [(0..3, "ONE")];
        (editor.model_mut().buffer_mut()).edit(edits, fe_buffer::Origin::User);
        cx.notify();
    });
    draw(cx);
    dispatch("diff.compare_saved", cx);
    let tabs = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| workbench.pane().read(cx).tabs().len())
    };
    assert_eq!(tabs(cx), 2, "the diff opens");
    let right = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
    let right = right.expect("the diff's right side is active");
    dispatch("git.next_change", cx);
    assert!(
        !asked_to_trust(&workbench, cx),
        "it moves between the hunks"
    );

    // A click on its change bar would open the file against HEAD: it reads
    // nothing, and says why.
    let weak = workbench.downgrade();
    cx.update(|_, cx| Workbench::change_bar_clicked(weak, right, 0..1, cx));
    draw(cx);
    assert_eq!(tabs(cx), 2, "no diff against HEAD opens");
    assert!(asked_to_trust(&workbench, cx));
}

#[gpui::test]
fn queued_branch_work_runs_no_git_once_the_root_is_untrusted(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let (root, marker) = (base.join("work"), base.join("ran"));
    booby_trapped(&root, &marker);
    git(&root, &["branch", "feat"]);
    let head = || git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let before = head();
    let (workbench, cx) = open_root(cx, &root);
    open(&workbench, &root.join("b.txt"), cx);
    trust(&workbench, cx);
    dispatch("git.switch_branch", cx);
    // What trusting it ran is done with.
    fs::remove_file(&marker).ok();

    // The switch, picked while trusted, waits its turn behind other work;
    // the root's untrusted before it runs.
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    cx.simulate_input("feat");
    draw(cx);
    cx.simulate_keystrokes("ctrl-n enter");
    draw(cx);
    untrust(&workbench, cx);
    for _ in 0..cx.update(|_, cx| Workbench::git_work_held(cx)) {
        cx.update(|_, cx| Workbench::release_git_work(0, cx));
        draw(cx);
    }
    assert_eq!(head(), before, "no branch switched");
    assert!(!marker.exists(), "no git ran in the folder");
}

#[gpui::test]
fn a_discard_asked_in_one_root_discards_nothing_once_another_is_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let (first, second) = (base.join("first"), base.join("second"));
    changed(&first);
    changed(&second);
    let a = || fs::read_to_string(first.join("a.txt")).unwrap();
    let (workbench, cx) = open_root(cx, &first);
    open(&workbench, &first.join("a.txt"), cx);
    trust(&workbench, cx);
    dispatch("git.discard_file", cx);
    assert!(cx.has_pending_prompt(), "it asks whether to discard");

    // Asked in the first root; answered once the second, trusted, is open.
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(second.clone(), window, cx)
        })
    });
    draw(cx);
    trust(&workbench, cx);
    cx.simulate_prompt_answer("Discard File");
    draw(cx);
    assert_eq!(a(), "one\ntwo\n", "nothing was discarded in the first root");
    let second_a = fs::read_to_string(second.join("a.txt")).unwrap();
    assert_eq!(second_a, "one\ntwo\n", "nor in the second");
}

#[gpui::test]
fn queued_branch_work_runs_no_git_once_its_window_is_closed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let (root, marker) = (base.join("work"), base.join("ran"));
    booby_trapped(&root, &marker);
    git(&root, &["branch", "feat"]);
    let head = || git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let before = head();
    let app = cx.clone();
    let (workbench, cx) = open_root(cx, &root);
    open(&workbench, &root.join("b.txt"), cx);
    trust(&workbench, cx);
    dispatch("git.switch_branch", cx);
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    cx.simulate_input("feat");
    draw(cx);
    cx.simulate_keystrokes("ctrl-n enter");
    draw(cx);
    assert_eq!(cx.update(|_, cx| Workbench::git_work_held(cx)), 1);

    // Its window closes while the switch waits.
    let released = workbench.downgrade();
    drop(workbench);
    cx.update(|window, _| window.remove_window());
    app.run_until_parked();
    assert!(released.upgrade().is_none(), "the workbench is released");
    fs::remove_file(&marker).ok();
    app.update(|cx| Workbench::release_git_work(0, cx));
    app.run_until_parked();
    assert_eq!(head(), before, "no branch switched");
    assert!(!marker.exists(), "no git ran in the folder");
}

#[gpui::test]
fn a_new_untrusted_root_shows_nothing_git_read_of_the_old_one(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let (first, second) = (base.join("first"), base.join("second"));
    changed(&first);
    fs::create_dir(&second).unwrap();
    let (workbench, cx) = open_root(cx, &first);
    let editor = open(&workbench, &first.join("a.txt"), cx);
    trust(&workbench, cx);
    assert!(has_bars(&editor, cx), "its changes show");
    let branch = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, _| workbench.title_branch.clone())
    };
    assert!(branch(cx).is_some(), "the branch shows");

    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(second.clone(), window, cx)
        })
    });
    draw(cx);
    assert!(!has_bars(&editor, cx), "the kept tab's change bars go");
    assert!(branch(cx).is_none(), "the old root's branch goes");
}
