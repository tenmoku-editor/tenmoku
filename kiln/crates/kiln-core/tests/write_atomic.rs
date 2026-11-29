// SPDX-License-Identifier: Apache-2.0

//! `write_atomic`: the bytes land whole or not at all, through a temp file beside the target
//! that is never a planted symlink, and nothing is left beside the file afterwards.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use kiln_core::platform::{WriteOptions, write_atomic};

/// No option asked for: the plain temp-and-rename.
fn plain() -> WriteOptions {
    WriteOptions::default()
}

/// The names in `dir`, sorted, as strings.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn writes_the_bytes_and_replaces_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");

    write_atomic(&path, b"first\n", plain()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"first\n");

    write_atomic(&path, b"second\n", plain()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"second\n");
}

#[test]
fn no_temp_file_is_left_after_success() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");

    write_atomic(&path, b"first\n", plain()).unwrap();
    write_atomic(&path, b"second\n", plain()).unwrap();

    assert_eq!(names(dir.path()), ["state.toml"], "temp file left behind");
}

#[test]
fn an_empty_write_truncates_what_was_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");
    fs::write(&path, "stale\n").unwrap();

    write_atomic(&path, b"", plain()).unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"");
    assert_eq!(names(dir.path()), ["state.toml"]);
}

/// The five fe-config savers rely on this: a file already sitting at the temp name is skipped,
/// never written through. `create_new` does not follow a symlink, and the counter moves on.
#[cfg(unix)]
#[test]
fn a_planted_temp_name_is_skipped_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");
    let victim = dir.path().join("victim");
    fs::write(&victim, "keep").unwrap();
    // The counter is shared by everything in the process, so plant a wide range of the names
    // the next write may pick: fe-config's own test plants 2000 of them.
    for n in 0..2000 {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.{n}.tmp", std::process::id()));
        std::os::unix::fs::symlink(&victim, name).unwrap();
    }

    write_atomic(&path, b"written\n", plain()).unwrap();

    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    assert_eq!(fs::read(&path).unwrap(), b"written\n");
}

/// A failure replaces nothing: the file that was there is still there, whole.
#[cfg(unix)]
#[test]
fn a_failed_write_leaves_the_file_as_it_was() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");
    write_atomic(&path, b"first\n", plain()).unwrap();

    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = write_atomic(&path, b"second\n", plain());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();

    // Root ignores the mode; anyone else cannot make the temp file.
    if let Err(error) = result {
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&path).unwrap(), b"first\n");
        assert_eq!(names(dir.path()), ["state.toml"], "temp file left behind");
    }
}

/// The one failure that happens after the temp file exists: the rename cannot replace a
/// directory. The temp must not be left behind.
#[test]
fn a_failed_rename_removes_the_temp_file() {
    let dir = tempfile::tempdir().unwrap();
    let occupied = dir.path().join("state.toml");
    fs::create_dir(&occupied).unwrap();

    let error = write_atomic(&occupied, b"written\n", plain()).unwrap_err();

    assert_ne!(error.kind(), io::ErrorKind::NotFound);
    assert!(occupied.is_dir(), "the directory was replaced");
    assert_eq!(names(dir.path()), ["state.toml"], "temp file left behind");
}

#[test]
fn a_missing_directory_is_an_error_and_makes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent");
    let path = missing.join("state.toml");

    let error = write_atomic(&path, b"written\n", plain()).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(!missing.exists(), "the directory was created");
}

/// `private` asked for: the file is its owner's business alone, whatever the umask would give.
#[cfg(unix)]
#[test]
fn private_creates_an_owner_only_file() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");

    write_atomic(
        &path,
        b"secret\n",
        WriteOptions {
            private: true,
            ..plain()
        },
    )
    .unwrap();

    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "mode was {mode:o}");
}

/// Not asked for, not applied: a caller that wrote 0644 files by hand still gets them, which is
/// what keeps the migrated savers' behaviour as it was.
#[cfg(unix)]
#[test]
fn the_default_leaves_the_mode_to_the_umask() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let by_hand = dir.path().join("by-hand.toml");
    let written = dir.path().join("state.toml");
    fs::write(&by_hand, "x").unwrap();

    write_atomic(&written, b"x", plain()).unwrap();

    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&written), mode(&by_hand));
}

/// `create_dirs` asked for: the parents are made, which is what the savers did themselves.
#[test]
fn create_dirs_makes_missing_parents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one").join("two").join("state.toml");

    write_atomic(
        &path,
        b"written\n",
        WriteOptions {
            create_dirs: true,
            ..plain()
        },
    )
    .unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"written\n");
    assert_eq!(names(&dir.path().join("one").join("two")), ["state.toml"]);
}

/// `sync_dir` asked for: the write goes through and leaves no temp. Whether the entries really
/// reached the disk is only observable across a crash, so that is not what this pins.
#[test]
fn sync_dir_option_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");

    write_atomic(
        &path,
        b"first\n",
        WriteOptions {
            sync_dir: true,
            ..plain()
        },
    )
    .unwrap();
    write_atomic(
        &path,
        b"second\n",
        WriteOptions {
            sync_dir: true,
            ..plain()
        },
    )
    .unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"second\n");
    assert_eq!(names(dir.path()), ["state.toml"]);
}

/// What the writers in fe-config do under load: every write is whole, and no temp survives.
#[test]
fn concurrent_writers_never_share_a_temp_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = Arc::new(dir.path().join("state.toml"));
    let bytes = "x".repeat(4096);

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (path, bytes) = (Arc::clone(&path), bytes.clone());
            std::thread::spawn(move || {
                for _ in 0..50 {
                    write_atomic(&path, bytes.as_bytes(), plain()).unwrap();
                    assert_eq!(fs::read(&*path).unwrap().len(), bytes.len());
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }

    assert_eq!(names(dir.path()), ["state.toml"], "temp files left behind");
}
