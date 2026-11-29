//! A language server that leaves the process group [`ProcessTree`] put it
//! in: killing it and dropping it still end it, because the kill reaches
//! the thread that owns the tree, which kills the server itself and not
//! only its group (follow-up of T2152 F1). That thread waits to be told
//! rather than waiting for the server, so the exit of a server nobody
//! killed is told here too.
//!
//! [`ProcessTree`]: kiln_core::platform::ProcessTree

use std::future::Future;
use std::path::Path;
use std::pin::pin;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use futures::AsyncBufReadExt;
use futures::future::{Either, select};
use futures::io::BufReader;

use crate::tests::WAIT;
use crate::{
    ExitInfo, LaunchCancel, LocalLauncher, ServerIo, ServerLauncher, ServerProcess, ServerSpec,
};

/// Set on the fake server, which is this test binary re-run as
/// [`regrouping_server`].
const ROLE: &str = "FE_LSP_TEST_REGROUPING_SERVER";

/// How long the fake server runs before ending itself. A kill that doesn't
/// reach it would otherwise hang the test's own drop of it for ever, so the
/// fixture bounds that rather than the test runner having to.
const SERVER_LIFE: Duration = Duration::from_secs(60);

/// The fake server: this test binary with [`ROLE`] set. A tree's program
/// leads a process group of its own, and a group leader may not `setsid`,
/// so it joins its launcher's group instead - the shortest way to be out of
/// the group whose id is its own pid - says so, and waits.
#[test]
fn regrouping_server() {
    if std::env::var_os(ROLE).is_none() {
        return;
    }
    let launcher = rustix::process::getppid().expect("the launcher is our parent");
    let group = rustix::process::getpgid(Some(launcher)).expect("the launcher's process group");
    rustix::process::setpgid(None, Some(group)).expect("join the launcher's group");
    println!("regrouped");
    std::io::Write::flush(&mut std::io::stdout()).unwrap();
    std::thread::spawn(|| {
        std::thread::sleep(SERVER_LIFE);
        std::process::exit(1);
    });
    // Until its stdin closes, which only the test's end does: a wait that
    // can't end early, so a kill that never arrives can't be read as one.
    let mut sunk = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sunk);
}

/// The fake server's spec: this binary, running [`regrouping_server`] alone.
fn regrouping_spec() -> ServerSpec {
    let mut spec = ServerSpec::new("regroup", std::env::current_exe().unwrap());
    spec.args = vec![
        "tests::launcher::regroup_kill::regrouping_server".into(),
        "--exact".into(),
        "--nocapture".into(),
        "--test-threads=1".into(),
    ];
    spec.env = vec![(ROLE.to_owned(), "1".to_owned())];
    spec
}

/// Launches the fake server in `dir` and reads its stdout until it says it
/// has left its group.
fn launch_regrouped(dir: &Path) -> ServerIo {
    let mut io = LocalLauncher
        .launch(&regrouping_spec(), dir, &LaunchCancel::new())
        .unwrap();
    let output = std::mem::replace(&mut io.output, Box::pin(futures::io::empty()));
    let mut output = BufReader::new(output);
    within(
        WAIT,
        "word from the fake server that it left its group",
        async {
            let mut line = String::new();
            loop {
                line.clear();
                let read = output.read_line(&mut line).await.unwrap();
                assert_ne!(read, 0, "the fake server's output ended before `regrouped`");
                if line.contains("regrouped") {
                    return;
                }
            }
        },
    );
    io
}

/// `work`'s answer; panics after `wait`, naming `what` it waited for and
/// how long the wait really took, so a bound that didn't hold is told apart
/// from work that never finished.
fn within<T>(wait: Duration, what: &str, work: impl Future<Output = T>) -> T {
    let started = Instant::now();
    let answer = async_io::block_on(async {
        match select(pin!(work), async_io::Timer::after(wait)).await {
            Either::Left((answer, _)) => Some(answer),
            Either::Right(_) => None,
        }
    });
    answer.unwrap_or_else(|| panic!("no {what} in {wait:?} (waited {:?})", started.elapsed()))
}

/// Whether dropping `process` returns within `wait`. A drop that hangs
/// holds its thread, not the test's.
fn dropped_within(wait: Duration, process: Box<dyn ServerProcess>) -> bool {
    let (done, dropped) = mpsc::channel();
    std::thread::Builder::new()
        .name("drop the fake server".to_owned())
        .spawn(move || {
            drop(process);
            let _ = done.send(());
        })
        .unwrap();
    dropped.recv_timeout(wait).is_ok()
}

/// A kill of a server that has left its group reaches the server itself, so
/// its exit is told and its drop returns; before, both waited for a
/// natural exit that a signal to the empty group could never bring about.
#[test]
fn a_server_that_leaves_its_group_is_killed_and_dropped() {
    let dir = tempfile::tempdir().unwrap();
    // Its stdin is held open throughout: the fake server ends when that
    // closes, so a kill that reaches it is the only way it can end here.
    let ServerIo {
        input: _input,
        mut process,
        ..
    } = launch_regrouped(dir.path());

    // The fixture is the bug's shape: nothing is left in the group whose id
    // is the server's pid, so a signal to that group misses the server.
    let pid = i32::try_from(process.pid().expect("a local server's pid")).unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    assert_ne!(
        rustix::process::getpgid(Some(pid)).unwrap(),
        pid,
        "the fake server still leads its own group"
    );

    process.kill();
    let exit: ExitInfo = within(WAIT, "exit after the kill", process.exited());
    assert_eq!(exit.signal, Some(9), "{exit:?}");

    // One never seen to exit ends with its drop.
    let ServerIo {
        input: _held,
        process,
        ..
    } = launch_regrouped(dir.path());
    assert!(dropped_within(WAIT, process), "dropping it didn't return");
}

/// The tree's owner waits to be told rather than waiting for the server
/// itself, so a server that nobody killed still has its own exit reported,
/// code and all - not the kill the owner would otherwise have to guess at.
#[test]
fn a_server_that_exits_by_itself_is_still_told_its_exit() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec = ServerSpec::new("quits", "/bin/sh");
    spec.args = vec!["-c".to_owned(), "exit 7".to_owned()];
    let ServerIo { mut process, .. } = LocalLauncher
        .launch(&spec, dir.path(), &LaunchCancel::new())
        .unwrap();

    let exit = within(WAIT, "the exit of a server left alone", process.exited());
    assert_eq!(
        exit,
        ExitInfo {
            code: Some(7),
            signal: None
        },
        "{exit:?}"
    );
}
