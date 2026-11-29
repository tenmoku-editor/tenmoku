//! What a read of the test lenses' targets watches, so the next sync reads
//! them again when that changes (T383 F1–F3): a manifest changed while
//! `cargo metadata` read it, a package whose target is outside its folder,
//! a member's manifest fixed after it broke a read, and a member added
//! under a workspace glob. Each reads through real `cargo`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::process_host::Spawns;
use crate::test_lens::{TargetsRead, changed, read_targets};

/// A temporary folder, and its canonical path, as cargo reports paths in it.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    (dir, root)
}

/// Writes each `(path, text)` under `root`, making its folders.
fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

fn read(root: &Path, known: &[PathBuf]) -> TargetsRead {
    read_targets(&Spawns::local(), root, known)
}

fn binaries(read: &TargetsRead) -> Vec<String> {
    read.targets.iter().map(|t| t.binary.clone()).collect()
}

const PACKAGE: &str = "[package]\nname = \"p\"\n";

/// A root package with the package `p` in `crates/p` as a path dependency,
/// which makes it a member, its library outside its folder: no `members`
/// entry or target folder leads to its manifest.
fn with_outside_member(root: &Path) {
    write(
        root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"root\"\n\n[dependencies]\np = { path = \"crates/p\" }\n\n\
                 [workspace]\n",
            ),
            ("src/lib.rs", ""),
            (
                "crates/p/Cargo.toml",
                "[package]\nname = \"p\"\n\n[lib]\npath = \"../../shared/lib.rs\"\n",
            ),
            ("shared/lib.rs", ""),
        ],
    );
}

#[test]
fn a_read_nothing_has_changed_since_is_kept() {
    let (_dir, root) = folder();
    write(&root, &[("Cargo.toml", PACKAGE), ("src/lib.rs", "")]);
    let read = read(&root, &[]);
    assert_eq!(binaries(&read), ["p"]);
    assert!(!changed(&read.stamps));
}

#[test]
fn a_manifest_changed_during_the_read_is_read_again() {
    let (_dir, root) = folder();
    write(&root, &[("Cargo.toml", PACKAGE), ("src/lib.rs", "")]);
    let manifest = root.join("Cargo.toml");
    // After cargo has read it, before its targets are taken.
    let spawns = Spawns::after_wait(move || {
        let more = "\n[[test]]\nname = \"more\"\npath = \"src/lib.rs\"\n";
        fs::write(&manifest, [PACKAGE, more].concat()).unwrap();
    });
    let read = read_targets(&spawns, &root, &[]);
    assert_eq!(binaries(&read), ["p"]);
    assert!(changed(&read.stamps));
}

#[test]
fn a_member_whose_target_is_outside_its_folder_is_watched() {
    let (_dir, root) = folder();
    with_outside_member(&root);
    let read = read(&root, &[]);
    let member = root.join("crates/p/Cargo.toml");
    assert!(read.members.contains(&member), "{:?}", read.members);
    let read = self::read(&root, &read.members);
    assert!(!changed(&read.stamps));
    fs::write(&member, [PACKAGE, "\n[lib]\npath = \"lib.rs\"\n"].concat()).unwrap();
    assert!(changed(&read.stamps));
}

#[test]
fn a_member_fixed_after_it_broke_the_read_is_read_again() {
    let (_dir, root) = folder();
    with_outside_member(&root);
    let known = read(&root, &[]).members;
    let member = root.join("crates/p/Cargo.toml");
    let fixed = fs::read_to_string(&member).unwrap();
    fs::write(&member, "[package\n").unwrap();
    let broken = read(&root, &known);
    assert!(broken.targets.is_empty());
    assert_eq!(broken.members, known);
    assert!(!changed(&broken.stamps));
    fs::write(&member, fixed).unwrap();
    assert!(changed(&broken.stamps));
}

/// A workspace whose members are `crates/*`, with one, `a`.
fn with_glob(root: &Path) {
    write(
        root,
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            ("crates/a/Cargo.toml", "[package]\nname = \"a\"\n"),
            ("crates/a/src/lib.rs", ""),
        ],
    );
}

#[test]
fn a_folder_added_under_a_member_glob_is_read_again() {
    let (_dir, root) = folder();
    with_glob(&root);
    let read = read(&root, &[]);
    assert_eq!(binaries(&read), ["a"]);
    assert!(!changed(&read.stamps));
    fs::create_dir(root.join("crates/b")).unwrap();
    assert!(changed(&read.stamps));
}

#[test]
fn a_manifest_added_under_a_member_glob_is_read_again() {
    let (_dir, root) = folder();
    with_glob(&root);
    fs::create_dir(root.join("crates/b")).unwrap();
    let read = read(&root, &[]);
    assert!(!changed(&read.stamps));
    write(
        &root,
        &[
            ("crates/b/Cargo.toml", "[package]\nname = \"b\"\n"),
            ("crates/b/src/lib.rs", ""),
        ],
    );
    assert!(changed(&read.stamps));
    let again = self::read(&root, &read.members);
    let mut found = binaries(&again);
    found.sort();
    assert_eq!(found, ["a", "b"]);
}
