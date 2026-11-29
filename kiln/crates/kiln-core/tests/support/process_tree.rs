// SPDX-License-Identifier: Apache-2.0

//! Helpers shared by the `ProcessTree` tests (`process_tree.rs`, `process_tree_handle.rs`):
//! scripts to run as a tree, and reading their output.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Far longer than any wait here: output still open this long was held by something not killed.
pub(crate) const EOF_WITHIN: Duration = Duration::from_secs(10);

/// Writes `body` to `name` in `dir`, and returns its path.
pub(crate) fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

/// The command that runs `script`: `sh` on Unix, the script itself (through `cmd.exe`) on
/// Windows. Its stdout is piped, the rest null.
pub(crate) fn command(script: &Path) -> Command {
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

/// Reads `stdout` until a line containing `marker`, and returns that line.
pub(crate) fn line_with(stdout: &mut BufReader<ChildStdout>, marker: &str) -> String {
    let mut line = String::new();
    loop {
        line.clear();
        let read = stdout.read_line(&mut line).unwrap();
        assert_ne!(read, 0, "the output ended before {marker:?}");
        if line.contains(marker) {
            return line;
        }
    }
}

/// Reads `stdout` to its end on a thread of its own, and says whether it ended within
/// [`EOF_WITHIN`].
pub(crate) fn ends(mut stdout: BufReader<ChildStdout>) -> bool {
    let (ended, ending) = mpsc::channel();
    thread::spawn(move || {
        let mut rest = Vec::new();
        let _ = stdout.read_to_end(&mut rest);
        let _ = ended.send(());
    });
    ending.recv_timeout(EOF_WITHIN).is_ok()
}
