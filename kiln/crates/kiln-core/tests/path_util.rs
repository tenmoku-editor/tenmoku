// SPDX-License-Identifier: Apache-2.0

//! Canonicalising and lexical path helpers.

use std::fs;
use std::path::{Path, PathBuf};

use kiln_core::path_util::{
    canonical_existing_prefix, canonical_or_self, normalize_lexical, resolve_beneath,
};

#[test]
fn canonical_or_self_returns_the_path_when_it_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope/file.txt");
    assert_eq!(canonical_or_self(&missing), missing);
}

#[cfg(unix)]
#[test]
fn canonical_or_self_resolves_a_symlinked_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("f.txt"), "").unwrap();
    std::os::unix::fs::symlink(&real, dir.path().join("link")).unwrap();
    assert_eq!(
        canonical_or_self(&dir.path().join("link/f.txt")),
        canonical_or_self(&real.join("f.txt")),
    );
    assert_ne!(canonical_or_self(&real), dir.path().join("link"));
}

#[test]
fn canonical_existing_prefix_keeps_the_missing_tail() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical_or_self(dir.path());
    assert_eq!(
        canonical_existing_prefix(&dir.path().join("a/b/c.txt")),
        root.join("a/b/c.txt"),
    );
}

#[test]
fn canonical_existing_prefix_resolves_the_nearest_existing_ancestor() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("a")).unwrap();
    let root = canonical_or_self(dir.path());
    assert_eq!(
        canonical_existing_prefix(&dir.path().join("a/new.txt")),
        root.join("a/new.txt"),
    );
    fs::write(dir.path().join("a/new.txt"), "").unwrap();
    assert_eq!(
        canonical_existing_prefix(&dir.path().join("a/new.txt")),
        root.join("a/new.txt"),
    );
}

#[test]
fn normalize_lexical_drops_dot_and_folds_dotdot() {
    assert_eq!(
        normalize_lexical(Path::new("/a/b/../c/./d")),
        PathBuf::from("/a/c/d")
    );
}

#[test]
fn normalize_lexical_keeps_a_leading_dotdot_when_relative_and_drops_it_at_a_root() {
    assert_eq!(
        normalize_lexical(Path::new("a/../../b")),
        PathBuf::from("../b")
    );
    assert_eq!(normalize_lexical(Path::new("/../b")), PathBuf::from("/b"));
}

#[test]
fn resolve_beneath_folds_dotdot_inside_the_root() {
    let root = Path::new("/r");
    assert_eq!(resolve_beneath(root, "a/../b/./c"), Some(root.join("b/c")));
    assert_eq!(resolve_beneath(root, ""), Some(root.to_path_buf()));
}

#[test]
fn resolve_beneath_refuses_a_path_that_leaves_the_root() {
    let root = Path::new("/r");
    assert_eq!(resolve_beneath(root, "../x"), None);
    assert_eq!(resolve_beneath(root, "a/../../x"), None);
}

#[test]
fn resolve_beneath_refuses_an_absolute_path() {
    let absolute = if cfg!(windows) { r"C:\x" } else { "/x" };
    assert_eq!(resolve_beneath(Path::new("/r"), absolute), None);
}
