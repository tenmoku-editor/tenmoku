// The launch handoff runs over Unix sockets; Windows builds stand in for
// them, and every launch there is its own instance.
#![cfg(unix)]

//! A launch through a symlink to the bundle's executable (`tenmoku` in PATH)
//! respawns its detached server from the real path inside the .app: the
//! server's main bundle, and so its Sparkle feed, depends on it.
//!
//! The test binary is its own fake app: copied to `X.app/Contents/MacOS/x`,
//! run through a symlink, it detaches (`probe`), and the detached copy writes
//! the path it was run as.

#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;
// cli.rs leaves the catalogue to the test build's includer.
#[allow(dead_code)]
#[path = "../src/ipc.rs"]
mod ipc;
#[path = "../src/l10n.rs"]
mod l10n;
#[allow(dead_code)]
#[path = "../src/wait.rs"]
mod wait;

use std::{
    fs,
    os::unix::fs::symlink,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const OUT: &str = "DETACH_PROBE_OUT";

/// Run only by [`detached_server_runs_from_the_canonical_path`], in a copy.
#[test]
fn probe() {
    let Some(out) = std::env::var_os(OUT) else {
        return;
    };
    if std::env::var_os("TENMOKU_FOREGROUND").is_some() {
        // The detached copy: say what it was run as.
        // Renamed into place, so that the file is whole once it exists.
        let out = std::path::PathBuf::from(out);
        let partial = out.with_extension("partial");
        fs::write(&partial, std::env::current_exe().unwrap().to_str().unwrap()).unwrap();
        fs::rename(partial, out).unwrap();
    } else {
        ipc::detach(false).unwrap();
    }
}

#[test]
fn detached_server_runs_from_the_canonical_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let macos = root.join("X.app/Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    let real = macos.join("x");
    fs::copy(std::env::current_exe().unwrap(), &real).unwrap();
    let link = root.join("tenmoku");
    symlink(&real, &link).unwrap();
    let out = root.join("out.txt");

    let status = Command::new(&link)
        .args(["probe", "--exact", "--nocapture", "--test-threads=1"])
        .env(OUT, &out)
        .env_remove("TENMOKU_FOREGROUND")
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "the parent probe failed: {status}");

    let deadline = Instant::now() + Duration::from_secs(30);
    while !out.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    let ran_as = fs::read_to_string(&out).expect("the detached server never ran");
    assert_eq!(
        ran_as,
        real.to_str().unwrap(),
        "assertion: the detached server must run from the path inside the .app"
    );
}
