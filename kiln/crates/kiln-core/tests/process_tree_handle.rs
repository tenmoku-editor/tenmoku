// SPDX-License-Identifier: Apache-2.0

//! A `TreeHandle` signals a `ProcessTree` owned by another thread: it ends the tree, grandchild
//! and all, and once the tree's program is reaped it signals nothing.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use kiln_core::platform::ProcessTree;

/// Far longer than any wait here: output still open this long was held by something not killed.
const EOF_WITHIN: Duration = Duration::from_secs(10);

/// Writes `body` to `name` in `dir`, and returns its path.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

/// The command that runs `script`: `sh` on Unix, the script itself (through `cmd.exe`) on
/// Windows. Its stdout is piped, the rest null.
fn command(script: &Path) -> Command {
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("sh");
        command.arg(script);
        command
    };
    #[cfg(windows)]
    let mut command = Command::new(script);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// Reads `stdout` until a line containing `marker`.
fn line_with(stdout: &mut BufReader<ChildStdout>, marker: &str) {
    let mut line = String::new();
    loop {
        line.clear();
        let read = stdout.read_line(&mut line).unwrap();
        assert_ne!(read, 0, "the output ended before {marker:?}");
        if line.contains(marker) {
            return;
        }
    }
}

/// Reads `stdout` to its end on a thread of its own, and says whether it ended within
/// [`EOF_WITHIN`].
fn ends(mut stdout: BufReader<ChildStdout>) -> bool {
    let (ended, ending) = mpsc::channel();
    thread::spawn(move || {
        let mut rest = Vec::new();
        let _ = stdout.read_to_end(&mut rest);
        let _ = ended.send(());
    });
    ending.recv_timeout(EOF_WITHIN).is_ok()
}

/// A program that starts a grandchild holding its stdout, says `held`, and waits; with
/// `ignore_term`, both ignore SIGTERM on Unix.
fn holder(dir: &Path, ignore_term: bool) -> Command {
    #[cfg(unix)]
    let script = script(
        dir,
        "holder.sh",
        &format!(
            "{}sleep 60 &\necho held\nwait\n",
            if ignore_term { "trap '' TERM\n" } else { "" }
        ),
    );
    #[cfg(windows)]
    let script = {
        let _ = ignore_term;
        script(
            dir,
            "holder.cmd",
            "@echo off\r\nstart \"\" /b ping -n 60 127.0.0.1\r\necho held\r\nping -n 60 127.0.0.1 >nul\r\n",
        )
    };
    command(&script)
}

#[test]
fn a_handle_ends_the_tree_from_another_thread() {
    let dir = tempfile::tempdir().unwrap();
    let mut tree = ProcessTree::spawn(&mut holder(dir.path(), false)).unwrap();
    let mut stdout = BufReader::new(tree.take_stdout().unwrap());
    line_with(&mut stdout, "held");

    let handle = tree.handle();
    // Only the handle, on another thread, ends the tree: the grandchild's output ends before the
    // tree itself is waited for, which would kill what is left on its own.
    let signalled = thread::spawn(move || handle.kill());
    assert!(signalled.join().unwrap(), "the handle signalled nothing");
    assert!(
        ends(stdout),
        "the grandchild still holds stdout after the handle killed the tree"
    );
    let status = tree.wait().unwrap();
    assert!(!status.success(), "{status:?}");
}

#[test]
fn a_handle_signalled_after_the_tree_is_reaped_is_a_no_op() {
    let dir = tempfile::tempdir().unwrap();
    let mut tree = ProcessTree::spawn(&mut holder(dir.path(), false)).unwrap();
    let mut stdout = BufReader::new(tree.take_stdout().unwrap());
    line_with(&mut stdout, "held");
    let handle = tree.handle();
    let killed = tree.kill().unwrap();
    assert!(ends(stdout));

    // Reaped: on Unix its group's id may be another's now, so neither is sent.
    assert!(!handle.terminate(), "a terminate was sent after the reap");
    assert!(!handle.clone().kill(), "a kill was sent after the reap");
    assert_eq!(tree.try_wait().unwrap(), Some(killed));
    // Held past the tree's drop, it still signals nothing.
    drop(tree);
    assert!(!handle.kill());
}

#[test]
fn terminate_then_kill_through_the_handle_ends_a_term_ignoring_child() {
    let dir = tempfile::tempdir().unwrap();
    let mut tree = ProcessTree::spawn(&mut holder(dir.path(), true)).unwrap();
    let mut stdout = BufReader::new(tree.take_stdout().unwrap());
    line_with(&mut stdout, "held");
    let handle = tree.handle();

    assert!(handle.terminate());
    // On Unix both ignore SIGTERM: still running after it. Windows has no SIGTERM, and the
    // terminate ended the job already.
    #[cfg(unix)]
    {
        thread::sleep(Duration::from_millis(300));
        assert_eq!(tree.try_wait().unwrap(), None, "SIGTERM ended the program");
    }
    // Not reaped by the terminate, so the kill is still sent; it, not the reap, ends the
    // grandchild.
    assert!(handle.kill(), "the kill after the terminate was not sent");
    assert!(ends(stdout), "the grandchild still holds stdout");
    let status = tree.wait().unwrap();
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(libc::SIGKILL),
        "{status:?}"
    );
    assert!(!status.success(), "{status:?}");
}
