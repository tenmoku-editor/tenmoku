//! `tenmoku --diff` with a path that isn't there: the real binary says so in
//! one line on stderr and exits 1, before any window or IPC.

use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Long enough for a cold debug binary; a window would keep it open past it.
const EXITS_WITHIN: Duration = Duration::from_secs(60);

#[test]
fn a_missing_file_exits_1_with_its_message_and_no_window() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tenmoku"))
        .args(["--diff", "missing", "b.txt"])
        .current_dir(dir.path())
        .env("TENMOKU_NO_IPC", "1")
        .env("TENMOKU_STATE_DIR", state.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > EXITS_WITHIN {
            child.kill().ok();
            panic!("still running: it opened a window");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "");
    let stderr = String::from_utf8(out.stderr).unwrap();
    // The folder as the process spells it (macOS's /private/var for /var),
    // then the name given.
    let said = stderr.strip_prefix("tenmoku: --diff can't compare ");
    let said = said.and_then(|rest| rest.strip_suffix(": no such file\n"));
    let path = said.unwrap_or_else(|| panic!("one line saying so: {stderr}"));
    assert!(std::path::Path::new(path).is_absolute(), "{stderr}");
    assert!(
        path.ends_with("missing") && !path.contains('\n'),
        "{stderr}"
    );
}
