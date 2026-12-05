//! A command the chat runs ([`crate::agent_command`]) as a process tree:
//! what it starts ends with it. The scripts run under [`posix_sh`], so on
//! Windows what they start is MSYS processes.

use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

use crate::{
    agent_command::{End, KillReason, Limits, Prepared, Program, RunningCommand},
    tests::{posix_sh, script_process_gone},
};

/// `sh -c script` in `cwd`, with this process's `PATH`.
fn sh(script: &str, cwd: &Path) -> Prepared {
    let sh = posix_sh();
    Prepared {
        argv: vec![sh.display().to_string(), "-c".to_owned(), script.to_owned()],
        program: Program::Given(sh),
        cwd: cwd.to_owned(),
        path: std::env::var_os("PATH"),
    }
}

/// Waits up to 30 s for `done`, which real processes bring about.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let give_up = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < give_up, "gave up waiting: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// The pid a script wrote to `file`.
fn pid_in(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap().trim().to_owned()
}

#[test]
fn cancelling_an_agent_command_ends_its_grandchildren() {
    let dir = tempfile::tempdir().unwrap();
    // The subshell that starts the grandchild exits at once, so nothing links
    // it to the command by parent. It inherits the ignored SIGTERM: only the
    // SIGKILL after the grace ends it. The pid file appears whole.
    let script = "trap '' TERM; (sleep 600 & echo $! > pid.tmp; mv pid.tmp pid); \
                  sleep 600 & wait";
    let limits = Limits {
        timeout: Duration::from_secs(60),
        grace: Duration::from_millis(200),
    };
    let running = RunningCommand::start(sh(script, dir.path()), limits).unwrap();
    let file = dir.path().join("pid");
    wait_until("the grandchild's pid", || file.exists());
    let grandchild = pid_in(&file);
    assert!(!script_process_gone(&grandchild), "it isn't running");

    running.cancel();
    assert_eq!(running.wait().end, End::Killed(KillReason::Cancelled));
    wait_until("the grandchild to end", || script_process_gone(&grandchild));
}

#[test]
fn a_command_that_exits_on_its_own_is_reaped_and_its_children_killed() {
    let dir = tempfile::tempdir().unwrap();
    let script = "echo $$ > leader; sleep 600 & echo $! > child; echo done; exit 3";
    let ran = RunningCommand::start(sh(script, dir.path()), Limits::secs(60))
        .unwrap()
        .wait();
    assert_eq!(ran.end, End::Exited(3));
    assert_eq!(ran.output.text(), "done\n");
    let child = pid_in(&dir.path().join("child"));
    wait_until("the child to end", || script_process_gone(&child));
    // Reaped, not left a zombie: no process has its id.
    #[cfg(unix)]
    {
        let leader: libc::pid_t = pid_in(&dir.path().join("leader")).parse().unwrap();
        // SAFETY: signal 0 only asks whether the process exists.
        assert_eq!(unsafe { libc::kill(leader, 0) }, -1);
    }
}
