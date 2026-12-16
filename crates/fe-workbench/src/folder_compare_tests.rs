use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use fe_git::ChangeKind;
use tempfile::TempDir;

use super::{CompareError, Entry, MAX_FILES, compare_folders, forwarding};

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// A temp dir holding empty folders `l` and `r`.
fn folders() -> (TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (left, right) = (dir.path().join("l"), dir.path().join("r"));
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    (dir, left, right)
}

fn entry(path: &str, kind: ChangeKind) -> Entry {
    Entry {
        path: path.into(),
        kind,
    }
}

#[test]
fn pairs_files_by_path() {
    let (dir, left, right) = folders();
    // Above both folders, so that it isn't a file of either.
    write(&dir.path().join(".gitignore"), b"target/\n");
    write(&left.join("same.txt"), b"same\n");
    write(&right.join("same.txt"), b"same\n");
    write(&left.join("changed.txt"), b"before\n");
    write(&right.join("changed.txt"), b"after, and longer\n");
    write(&left.join("only_l.txt"), b"left\n");
    write(&right.join("only_r.txt"), b"right\n");
    write(&left.join("target/x"), b"left build\n");
    write(&right.join("target/x"), b"right build\n");
    write(&left.join("img.bin"), &[0, 159, 146, 150]);
    write(&right.join("img.bin"), &[0, 159, 146, 151]);

    let comparison = compare_folders(&left, &right, &AtomicBool::new(false)).unwrap();

    assert_eq!(
        comparison.entries,
        [
            entry("changed.txt", ChangeKind::Modified),
            entry("img.bin", ChangeKind::Modified),
            entry("only_l.txt", ChangeKind::Deleted),
            entry("only_r.txt", ChangeKind::Added),
        ]
    );
    assert_eq!(comparison.identical, 1);
}

#[test]
fn same_length_different_bytes_is_modified() {
    let (_dir, left, right) = folders();
    // They differ only past the first chunk.
    let mut bytes = vec![b'a'; 200_000];
    write(&left.join("big"), &bytes);
    write(&left.join("copy"), &bytes);
    write(&right.join("copy"), &bytes);
    *bytes.last_mut().unwrap() = b'b';
    write(&right.join("big"), &bytes);

    let comparison = compare_folders(&left, &right, &AtomicBool::new(false)).unwrap();

    assert_eq!(comparison.entries, [entry("big", ChangeKind::Modified)]);
    assert_eq!(comparison.identical, 1);
}

#[test]
fn cancel_stops_the_walk() {
    let (_dir, left, right) = folders();
    write(&left.join("a"), b"a");
    let cancel = AtomicBool::new(true);

    assert_eq!(
        compare_folders(&left, &right, &cancel),
        Err(CompareError::Cancelled)
    );
    assert!(cancel.load(Ordering::Relaxed));
}

#[test]
fn cancel_reaches_a_walk_that_has_sent_no_files() {
    let (cancel, stop) = (AtomicBool::new(false), AtomicBool::new(false));

    // Stands for a walk of folders alone, which never calls back.
    forwarding(&cancel, &stop, || {
        cancel.store(true, Ordering::Relaxed);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(stop.load(Ordering::Relaxed));
    });
}

/// What the walk listed can be something else by the time it's compared.
#[cfg(unix)]
#[test]
fn a_path_replaced_since_the_walk_is_not_read() {
    use std::{ffi::CString, os::unix::ffi::OsStrExt, os::unix::fs::symlink};

    let (dir, left, right) = folders();
    let outside = dir.path().join("outside");
    write(&outside.join("x"), b"x");
    write(&left.join("sub/x"), b"x");
    write(&left.join("fifo"), b"");
    let fifo = right.join("fifo");
    let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    symlink(&outside, right.join("sub")).unwrap();
    let (left, right) = (left.canonicalize().unwrap(), right.canonicalize().unwrap());
    let cancel = AtomicBool::new(false);

    // Both return, without waiting for a writer of the FIFO.
    for path in ["fifo", "sub/x"] {
        assert!(super::same_bytes((&left, &right), Path::new(path), &cancel).is_err());
    }
}

#[test]
fn over_20000_files_is_an_error() {
    let (_dir, left, right) = folders();
    for i in 0..MAX_FILES {
        File::create(right.join(i.to_string())).unwrap();
    }
    let cancel = AtomicBool::new(false);
    let at_limit = compare_folders(&left, &right, &cancel).unwrap();
    assert_eq!(at_limit.entries.len(), 20_000);

    File::create(right.join("one-more")).unwrap();

    assert_eq!(
        compare_folders(&left, &right, &cancel),
        Err(CompareError::TooManyFiles)
    );
    // Going over the limit isn't a cancel.
    assert!(!cancel.load(Ordering::Relaxed));
}
