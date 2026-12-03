//! A folder trusted only by an ancestor's decision was never shown to the
//! user (a repository cloned under a trusted `~/code`): its tasks file's
//! entries aren't consented to as it becomes trusted, and each asks before
//! its first run. One the user trusted itself still has what's there
//! consented to (security review 2 W1).

use std::{fs, path::PathBuf, sync::Arc};

use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{
    Workbench,
    task_commands::TestFiles,
    task_defs::TASKS_FILE,
    terminal_panel::terminal_tabs_tests::{run, until},
    tests::{Disk, no_servers, open_root},
};

/// A workbench, its window active so it asks and its sessions fake, rooted
/// at `clone` in a temporary folder, whose tasks file's default build task
/// runs `planted`; and that folder, canonical.
fn cloned(
    cx: &mut TestAppContext,
) -> (
    Entity<Workbench>,
    &mut VisualTestContext,
    PathBuf,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let parent = dunce::canonicalize(dir.path()).unwrap();
    let root = parent.join("clone");
    let tasks = root.join(TASKS_FILE);
    fs::create_dir_all(tasks.parent().unwrap()).unwrap();
    fs::write(
        tasks,
        "[[task]]\nlabel = \"build\"\ncommand = [\"planted\"]\n\
         group = \"build\"\ndefault = true\n",
    )
    .unwrap();
    cx.update(|cx| {
        no_servers(cx);
        cx.set_global(TestFiles(Arc::new(Disk)));
    });
    let (workbench, cx) = open_root(cx, &root);
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    let terminal = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    terminal.update(cx, |terminal, _| terminal.fake_sessions = true);
    (workbench, cx, parent, dir)
}

/// How many sessions `workbench` started.
fn started(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    let terminal = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    terminal.read_with(cx, |terminal, _| terminal.started_options.len())
}

#[gpui::test]
fn a_task_under_a_trusted_parent_asks_before_its_first_run(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (workbench, cx, parent, _dir) = cloned(cx);
    cx.update(|_, cx| crate::trust::decide(&parent, true, cx));
    until(cx, "the root trusted", |cx| {
        workbench.read_with(cx, |workbench, _| workbench.root_trusted())
    });

    run("tasks.run_build", cx);
    until(cx, "a prompt or a start", |cx| {
        cx.has_pending_prompt() || started(&workbench, cx) > 0
    });
    assert_eq!(started(&workbench, cx), 0);
    let (question, detail) = cx.pending_prompt().expect("a prompt");
    assert!(question.contains("build"), "{question}");
    assert!(detail.contains("Runs: planted"), "{detail}");

    cx.simulate_prompt_answer("Allow");
    until(cx, "the task allowed", |cx| started(&workbench, cx) == 1);
}

#[gpui::test]
fn a_task_in_a_folder_trusted_itself_runs_unasked(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (workbench, cx, _, _dir) = cloned(cx);
    crate::tests::trust(&workbench, cx);

    run("tasks.run_build", cx);
    until(cx, "a start", |cx| started(&workbench, cx) == 1);
    assert!(!cx.has_pending_prompt());
}
