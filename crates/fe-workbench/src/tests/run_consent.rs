//! Consent for what a project's task and launch files run
//! ([`crate::run_consent`]): a task or configuration written after the folder
//! was trusted asks before it starts, through the native prompt.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gpui::{Entity, TestAppContext};

use crate::{
    Workbench, set_extension_consent_file,
    task_commands::project_files,
    task_defs::{Group, Source, TASKS_FILE, Task, TaskCommand},
    terminal_panel::terminal_tabs_tests::{run, until},
    test_runnables::{Runnable, RunnableKind, test_command},
    tests::{
        debug_session::{self, Debug},
        draw, toasts,
    },
};

/// A tasks file whose default build task, `build`, runs `program`.
fn build_task(program: &str) -> String {
    format!(
        "[[task]]\nlabel = \"build\"\ncommand = [\"{program}\", \"it\"]\n\
         group = \"build\"\ndefault = true\n"
    )
}

fn write(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The debug tests' trusted workbench, whose terminals are fakes, on a
/// project with `files`.
fn project<'a>(cx: &'a mut TestAppContext, files: &[(&str, &str)]) -> Debug<'a> {
    debug_session::trusted(cx, files, debug_session::script)
}

/// [`project`] with a `build` task running `first`.
fn building(cx: &mut TestAppContext) -> Debug<'_> {
    project(cx, &[(TASKS_FILE, &build_task("first"))])
}

/// A project with a launch file and the tasks it names.
fn debugged(cx: &mut TestAppContext) -> Debug<'_> {
    project(cx, &debug_session::launch_file())
}

/// The debugger's workbench.
fn workbench(debug: &mut Debug) -> Entity<Workbench> {
    debug
        .cx
        .update(|window, _| window.root::<Workbench>().flatten())
        .expect("the window's workbench")
}

/// Records whether the root is trusted, running nothing it leaves to the
/// background.
fn decide(debug: &mut Debug, trusted: bool) {
    let workbench = workbench(debug);
    workbench.update(debug.cx, |workbench, cx| {
        workbench.set_root_trust(trusted, cx)
    });
}

fn set_trust(debug: &mut Debug, trusted: bool) {
    decide(debug, trusted);
    draw(debug.cx);
}

/// Runs the default build task.
fn build(debug: &mut Debug) {
    run("tasks.run_build", debug.cx);
    draw(debug.cx);
}

fn run_task(debug: &mut Debug, task: Task) {
    let workbench = workbench(debug);
    debug.cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| workbench.run_task(task, window, cx));
    });
    draw(debug.cx);
}

/// The program each session started so far runs.
fn started(debug: &mut Debug) -> Vec<String> {
    let at = workbench(debug);
    let terminal = at.read_with(debug.cx, |workbench, _| workbench.terminal().clone());
    terminal.read_with(debug.cx, |terminal, _| {
        (terminal.started_options.iter())
            .filter_map(|options| options.shell.as_ref())
            .map(|(program, _)| program.clone())
            .collect()
    })
}

fn answer(debug: &mut Debug, answer: &str) {
    debug.cx.simulate_prompt_answer(answer);
    draw(debug.cx);
}

/// The pending prompt's question and detail.
fn prompt(debug: &mut Debug) -> (String, String) {
    debug.cx.pending_prompt().expect("a prompt")
}

/// A task rewritten after the folder was trusted, as a plugin with
/// `fs.write` can, doesn't run until the user allows it.
#[gpui::test]
fn a_task_changed_after_trust_waits_for_consent(cx: &mut TestAppContext) {
    let mut debug = building(cx);
    write(&debug.root, TASKS_FILE, &build_task("second"));
    build(&mut debug);
    assert_eq!(started(&mut debug), Vec::<String>::new());
    let (question, detail) = prompt(&mut debug);
    assert!(question.contains("tasks.toml"), "{question}");
    assert!(question.contains("build"), "{question}");
    // What it ran before, then what it would run now.
    let before = detail.find("Runs: first").expect(&detail);
    let now = detail.find("Runs: second").expect(&detail);
    assert!(before < now, "{detail}");
    assert!(detail.contains("Argument: it"), "{detail}");

    answer(&mut debug, "Allow");
    assert_eq!(started(&mut debug), ["second"]);
    // Asked once.
    build(&mut debug);
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), ["second", "second"]);
}

/// Plugins reach a folder once the update that trusted it is done: what's
/// consented to is what its files held before then, though nothing left to
/// the background has run.
#[gpui::test]
fn a_task_written_as_soon_as_the_folder_is_trusted_waits_for_consent(cx: &mut TestAppContext) {
    let mut debug = building(cx);
    set_trust(&mut debug, false);
    decide(&mut debug, true);
    write(&debug.root, TASKS_FILE, &build_task("second"));
    draw(debug.cx);
    build(&mut debug);
    assert_eq!(started(&mut debug), Vec::<String>::new());
    assert!(prompt(&mut debug).1.contains("Runs: second"));
}

/// A task the editor makes, as a Go test's, isn't a tasks file's, though a
/// file has one of its label: in the same folder or another.
#[gpui::test]
fn a_task_made_by_the_editor_is_not_taken_for_a_files(cx: &mut TestAppContext) {
    let mut debug = building(cx);
    build(&mut debug);
    assert_eq!(started(&mut debug), ["first"]);
    let made = |root: &Path, program: &str| Task {
        label: "build".to_owned(),
        command: TaskCommand::Argv(vec![program.to_owned()]),
        cwd: root.to_owned(),
        env: Default::default(),
        group: Some(Group::Test),
        default: false,
        source: Source::Editor,
        problem_matcher: Some("go".to_owned()),
        ports: Vec::new(),
    };
    let here = made(&debug.root, "here");
    run_task(&mut debug, here);
    assert!(!debug.cx.has_pending_prompt());

    let other = tempfile::tempdir().unwrap();
    let other: PathBuf = dunce::canonicalize(other.path()).unwrap();
    let at = workbench(&mut debug);
    debug.cx.update(|window, cx| {
        at.update(cx, |workbench, cx| {
            workbench.set_root(other.clone(), window, cx)
        });
    });
    draw(debug.cx);
    set_trust(&mut debug, true);
    // Even one that runs what the first folder's file does.
    for program in ["there", "first"] {
        let there = made(&other, program);
        run_task(&mut debug, there);
        assert!(!debug.cx.has_pending_prompt(), "{program}");
    }
    assert_eq!(started(&mut debug).last().unwrap(), "first");
}

/// Refusing a tasks file's entry doesn't refuse the Go test the editor makes
/// that runs the same, whether or not the entry is still there.
#[gpui::test]
fn a_refused_file_task_does_not_hold_back_the_same_go_test(cx: &mut TestAppContext) {
    let mut debug = project(
        cx,
        &[
            (TASKS_FILE, &build_task("first")),
            ("go.mod", "module adder\n"),
        ],
    );
    let entry = "[[task]]\nlabel = \"Test: TestAdds\"\n\
         command = [\"go\", \"test\", \"-run\", \"^TestAdds$\", \".\"]\n\
         group = \"build\"\ndefault = true\n";
    write(&debug.root, TASKS_FILE, entry);
    build(&mut debug);
    answer(&mut debug, "Don't Allow");
    assert_eq!(started(&mut debug), Vec::<String>::new());

    let adds = Runnable {
        name: "TestAdds".to_owned(),
        kind: RunnableKind::Test,
        rows: 0..1,
        selector: "TestAdds".to_owned(),
        exact: true,
    };
    let files = debug.cx.update(|_, cx| project_files(cx));
    let path = debug.root.join("adder_test.go");
    let task = test_command(&*files, "go", &adds, &path, &debug.root).unwrap();
    run_task(&mut debug, task.clone());
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), ["go"]);

    fs::remove_file(debug.root.join(TASKS_FILE)).unwrap();
    run_task(&mut debug, task);
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), ["go", "go"]);
}

#[gpui::test]
fn a_refused_task_stays_unasked_until_it_changes(cx: &mut TestAppContext) {
    let mut debug = building(cx);
    write(&debug.root, TASKS_FILE, &build_task("second"));
    build(&mut debug);
    answer(&mut debug, "Don't Allow");
    build(&mut debug);
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), Vec::<String>::new());
    let at = workbench(&mut debug);
    let said = toasts(&at, debug.cx);
    assert!(
        said.iter()
            .any(|toast| toast.starts_with("build didn't run")),
        "{said:?}"
    );
    // What was allowed still is.
    write(&debug.root, TASKS_FILE, &build_task("first"));
    build(&mut debug);
    assert_eq!(started(&mut debug), ["first"]);
    // Another change asks.
    write(&debug.root, TASKS_FILE, &build_task("third"));
    build(&mut debug);
    assert!(prompt(&mut debug).1.contains("Runs: third"));
}

#[gpui::test]
fn each_part_of_what_a_task_runs_asks(cx: &mut TestAppContext) {
    let mut debug = building(cx);
    for change in ["cwd = \"sub\"\n", "env = { PATH = \"sub\" }\n"] {
        let tasks = format!("{}{change}", build_task("first"));
        write(&debug.root, TASKS_FILE, &tasks);
        build(&mut debug);
        prompt(&mut debug);
        answer(&mut debug, "Don't Allow");
    }
    // What doesn't change what runs doesn't.
    let tasks = format!("{}problem_matcher = \"gcc\"\n", build_task("first"));
    write(&debug.root, TASKS_FILE, &tasks);
    build(&mut debug);
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), ["first"]);
}

#[gpui::test]
fn consents_last_until_the_folder_is_untrusted(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let consent = state.path().join("consent.toml");
    cx.update(|cx| set_extension_consent_file(cx, consent.clone()));
    let mut debug = building(cx);
    // A later session reads them from the consent file: a change made while
    // none had the folder open asks.
    assert!(fs::read_to_string(&consent).unwrap().contains("first"));
    write(&debug.root, TASKS_FILE, &build_task("second"));
    debug
        .cx
        .update(|_, cx| set_extension_consent_file(cx, consent.clone()));
    build(&mut debug);
    assert!(prompt(&mut debug).1.contains("Runs: second"));
    answer(&mut debug, "Don't Allow");
    assert_eq!(started(&mut debug), Vec::<String>::new());

    // Trusted again, the folder consents to what's there then.
    set_trust(&mut debug, false);
    assert!(!fs::read_to_string(&consent).unwrap().contains("second"));
    set_trust(&mut debug, true);
    build(&mut debug);
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), ["second"]);
}

/// Whether a start is under way, and whether there's a session.
fn start_and_session(debug: &mut Debug) -> (bool, bool) {
    let workbench = workbench(debug);
    let debugger = debug
        .cx
        .update(|_, cx| workbench.update(cx, |workbench, cx| workbench.debugger(cx)))
        .expect("the window's debugger");
    debugger.read_with(debug.cx, |debugger, _| {
        (debugger.starting().is_some(), debugger.state().is_some())
    })
}

/// A launch configuration rewritten after the folder was trusted doesn't
/// start until the user allows it.
#[gpui::test]
fn a_launch_configuration_changed_after_trust_waits_for_consent(cx: &mut TestAppContext) {
    let mut debug = debugged(cx);
    let [(file, text), _] = debug_session::launch_file();
    write(
        &debug.root,
        file,
        &text.replace("debug/main", "debug/other"),
    );
    debug.start("main");
    assert!(debug.cx.has_pending_prompt());
    assert_eq!(start_and_session(&mut debug), (true, false));
    let (question, detail) = prompt(&mut debug);
    assert!(question.contains("launch.toml"), "{question}");
    assert!(question.contains("main"), "{question}");
    assert!(detail.contains("debug/other"), "{detail}");
    answer(&mut debug, "Allow");
    // The session starts on a thread of its own.
    let at = workbench(&mut debug);
    until(debug.cx, "a session", |cx| {
        let debugger = cx.update(|_, cx| at.update(cx, |w, cx| w.debugger(cx)));
        debugger.is_some_and(|d| d.read_with(cx, |d, _| d.state().is_some()))
    });
}

#[gpui::test]
fn a_refused_launch_configuration_gives_up_the_start(cx: &mut TestAppContext) {
    let mut debug = debugged(cx);
    let [(file, text), _] = debug_session::launch_file();
    write(
        &debug.root,
        file,
        &text.replace("debug/main", "debug/other"),
    );
    debug.start("main");
    assert!(debug.cx.has_pending_prompt());
    answer(&mut debug, "Don't Allow");
    assert_eq!(start_and_session(&mut debug), (false, false));
    debug.start("main");
    assert!(!debug.cx.has_pending_prompt());
    assert_eq!(start_and_session(&mut debug), (false, false));
}

#[gpui::test]
fn a_changed_pre_launch_task_is_asked_about_before_it_runs(cx: &mut TestAppContext) {
    let mut debug = debugged(cx);
    let [_, (file, text)] = debug_session::launch_file();
    write(&debug.root, file, &text.replace("\"build\"]", "\"other\"]"));
    debug.start("built");
    assert!(debug.cx.has_pending_prompt());
    assert_eq!(started(&mut debug), Vec::<String>::new());
    let (question, detail) = prompt(&mut debug);
    assert!(question.contains("tasks.toml"), "{question}");
    assert!(detail.contains("Argument: other"), "{detail}");
    // The pre-launch build, in its tab.
    answer(&mut debug, "Allow");
    assert_eq!(started(&mut debug), ["cargo"]);
}

#[gpui::test]
fn a_launch_json_configuration_added_after_trust_waits_for_consent(cx: &mut TestAppContext) {
    let mut debug = debugged(cx);
    let json = r#"{"configurations": [{"name": "added", "type": "fake",
        "request": "launch", "program": "${workspaceFolder}/target/debug/main",
        "initCommands": ["run this"]}]}"#;
    write(&debug.root, ".vscode/launch.json", json);
    debug.start("added");
    assert!(debug.cx.has_pending_prompt());
    assert_eq!(start_and_session(&mut debug), (true, false));
    let (question, detail) = prompt(&mut debug);
    assert!(question.contains("launch.json"), "{question}");
    assert!(detail.contains("run this"), "{detail}");
}
