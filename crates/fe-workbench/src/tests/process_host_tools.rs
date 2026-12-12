//! The external formatter, vim filters and the git CLI start through the
//! window's `ProcessHost` (T2060, D § 5): a wrapper that records every
//! spawn sees a formatter run, a `!` filter, `git blame`, a stage's
//! `git ls-files` and a fetch's `git rev-parse` go through it. And a run
//! whose program has closed its output still ends at its deadline.

use std::{ffi::OsString, fs, path::Path};

#[cfg(unix)]
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use fe_gpui::EditorView;
#[cfg(unix)]
use fe_gpui::set_vim_enabled;
#[cfg(unix)]
use fe_host::{ErrPipe, Pipe, ProcSpec, ProcStdio, ProcessHost as _};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{draw, git, no_servers, open_with_hosts, posix_sh, process_host::Spawns, run_command};
#[cfg(unix)]
use crate::external_format::{Capped, Stop, run_capped};
use crate::{
    Launch, Workbench,
    external_format::{RunOutput, RunSpec},
};

/// A trusted window on a repository whose `a.rs` is `a\nb\n` in HEAD and
/// `a\nc\n` on disk, open and focused, its programs started through
/// `spawns`, and no language server started ([`no_servers`]), which would
/// outlive the test: the window, and the file's editor.
fn window<'a>(
    cx: &'a mut TestAppContext,
    spawns: &Spawns,
    root: &Path,
) -> (
    Entity<Workbench>,
    Entity<EditorView>,
    &'a mut VisualTestContext,
) {
    cx.executor().allow_parking();
    git(root, &["init", "-q"]);
    fs::write(root.join("a.rs"), "a\nb\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    fs::write(root.join("a.rs"), "a\nc\n").unwrap();
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let mut hosts = crate::local_hosts();
    hosts.process = std::sync::Arc::new(spawns.clone());
    cx.update(no_servers);
    let (workbench, cx, _) = open_with_hosts(cx, launch, hosts);
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = root.join("a.rs");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    draw(cx);
    let editor = workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("a.rs is open");
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    draw(cx);
    (workbench, editor, cx)
}

/// Whether `spawns` has seen `program` with `args` first.
fn spawned(spawns: &Spawns, program: &str, args: &[&str]) -> bool {
    let wanted: Vec<OsString> = (std::iter::once(program).chain(args.iter().copied()))
        .map(OsString::from)
        .collect();
    (spawns.argv().iter()).any(|argv| argv.starts_with(&wanted))
}

#[gpui::test]
fn the_windows_format_runner_runs_on_its_host(cx: &mut TestAppContext) {
    let spawns = Spawns::local();
    let dir = tempfile::tempdir().unwrap();
    let (workbench, _, cx) = window(cx, &spawns, dir.path());
    let runner = workbench.read_with(cx, |workbench, _| workbench.format_runner.clone());
    let sh = posix_sh().into_os_string();
    let run = runner.run(RunSpec {
        program: sh.clone(),
        args: vec!["-c".into(), "echo formatted".into()],
        cwd: Some(dir.path().to_owned()),
        stdin: None,
    });
    // Answered from a thread of its own, which no executor drives.
    let output = futures::executor::block_on(run).unwrap();
    let formatted = RunOutput {
        code: Some(0),
        stdout: b"formatted\n".to_vec(),
        stderr: Vec::new(),
    };
    assert_eq!(output, formatted);
    let sh = sh.to_string_lossy().into_owned();
    assert!(spawned(&spawns, &sh, &["-c", "echo formatted"]));
}

#[cfg(unix)]
#[gpui::test]
fn a_vim_filter_runs_on_the_windows_host(cx: &mut TestAppContext) {
    // Woken once a program has been waited for, on its thread: the filter's,
    // or another the window started first (`cargo metadata`).
    let (waited, wait) = mpsc::channel();
    let spawns = Spawns::after_wait(move || {
        let _ = waited.send(());
    });
    let dir = tempfile::tempdir().unwrap();
    let (_, editor, cx) = window(cx, &spawns, dir.path());
    cx.update(|_, cx| set_vim_enabled(cx, true));
    draw(cx);
    cx.simulate_keystrokes(":");
    cx.simulate_input(".!echo filtered");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let filter = ["-c", "echo filtered"].map(OsString::from);
    let ran = |spawns: &Spawns| spawns.argv().iter().any(|argv| argv[1..] == filter);
    // The filter is spawned before its wait returns, so it is seen by the
    // time its own wake arrives.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !ran(&spawns) {
        let left = deadline.saturating_duration_since(Instant::now());
        wait.recv_timeout(left).unwrap_or_else(|_| {
            panic!("the filter never ran: {:?}", spawns.argv());
        });
    }
    // Its output lands in the text once the app hears of it.
    let give_up = Instant::now() + Duration::from_secs(60);
    while editor.read_with(cx, |editor, _| editor.model().text().to_string()) != "filtered\nc\n" {
        assert!(Instant::now() < give_up, "the output never landed");
        draw(cx);
    }
}

#[gpui::test]
fn a_stage_runs_git_on_the_windows_host(cx: &mut TestAppContext) {
    let spawns = Spawns::local();
    let dir = tempfile::tempdir().unwrap();
    let (_, _, cx) = window(cx, &spawns, dir.path());
    cx.simulate_keystrokes("down");
    run_command("git.stage_hunk", cx);
    let ls_files = ["--literal-pathspecs", "ls-files", "--stage"];
    assert!(spawned(&spawns, "git", &ls_files), "{:?}", spawns.argv());
}

#[gpui::test]
fn a_line_commit_runs_git_blame_on_the_windows_host(cx: &mut TestAppContext) {
    let spawns = Spawns::local();
    let dir = tempfile::tempdir().unwrap();
    let (_, _, cx) = window(cx, &spawns, dir.path());
    run_command("git.open_line_commit", cx);
    let blame = ["blame", "--porcelain", "-L", "1,1", "HEAD", "--", "a.rs"];
    assert!(spawned(&spawns, "git", &blame), "{:?}", spawns.argv());
}

#[gpui::test]
fn a_fetch_runs_git_on_the_windows_host(cx: &mut TestAppContext) {
    let spawns = Spawns::local();
    let dir = tempfile::tempdir().unwrap();
    let (_, _, cx) = window(cx, &spawns, dir.path());
    run_command("git.fetch", cx);
    let common_dir = ["rev-parse", "--git-common-dir"];
    assert!(spawned(&spawns, "git", &common_dir), "{:?}", spawns.argv());
}

/// A program that closes its stdout and stderr, then runs on: the run ends
/// at its deadline, timed out, and the program is killed and reaped.
#[cfg(unix)]
#[test]
fn a_run_past_its_deadline_after_its_output_closed_times_out() {
    // Woken once the program has been reaped.
    let (waited, wait) = mpsc::channel();
    let spawns = Spawns::after_wait(move || {
        let _ = waited.send(());
    });
    let dir = tempfile::tempdir().unwrap();
    let io = spawns
        .spawn(ProcSpec {
            program: posix_sh().into_os_string(),
            args: vec!["-c".into(), "exec >/dev/null 2>&1; sleep 30".into()],
            env: Vec::new(),
            cwd: dir.path().to_owned(),
            stdio: ProcStdio {
                stdin: Pipe::Null,
                stdout: Pipe::Piped,
                stderr: ErrPipe::Piped,
            },
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_millis(200);
    let ended = run_capped(io, None, 64, &Stop::default(), Some(deadline), || {});
    assert!(matches!(ended, Capped::TimedOut), "{ended:?}");
    wait.recv_timeout(Duration::from_secs(10))
        .expect("the program was killed and reaped");
}
