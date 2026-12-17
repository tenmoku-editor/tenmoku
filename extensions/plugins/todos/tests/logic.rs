// SPDX-License-Identifier: Apache-2.0

//! What needs no host, natively: these run under `cargo test` here (`cargo test --manifest-path
//! extensions/plugins/todos/Cargo.toml`) and in the workspace's own test run, which declares this
//! file from `crates/fe-workbench/tests/first_party_todos.rs`.

#[path = "../src/todos_core.rs"]
// The workspace lints unreachable `pub`; not all of it is used here.
#[allow(dead_code, unreachable_pub)]
mod todos_core;

#[path = "../src/walk.rs"]
#[allow(dead_code, unreachable_pub)]
mod walk;

use std::collections::BTreeSet;
use std::fs;

use todos_core::{
    FileKey, Globs, Hit, Keywords, MAX_FILE_ITEMS, MAX_ITEMS, MAX_LABEL_CHARS, MAX_SAVED, Pending,
    Results,
};

fn keywords() -> Keywords {
    Keywords::new(["TODO", "FIXME", "HACK"].map(str::to_owned))
}

/// `(line, start, end, label)` of each hit in `text`.
fn scan(text: &str) -> Vec<(u32, u32, u32, String)> {
    (keywords().scan(text).into_iter())
        .map(|hit| (hit.line, hit.start, hit.end, hit.label))
        .collect()
}

#[test]
fn a_keyword_is_a_whole_word_before_a_colon_or_a_user() {
    assert_eq!(
        scan("a\r\n// é TODO: one \r\n/* FIXME(ana): two */"),
        [
            (1, 6, 10, "TODO: one".to_owned()),
            (2, 3, 8, "FIXME(ana): two".to_owned()),
        ]
    );
    for none in [
        "TODOS: a",
        "xTODO: a",
        "TODO a",
        "TODO(): a",
        "TODO(a: b",
        "todo: a",
        "TODO (a): b",
    ] {
        assert_eq!(scan(none), [], "{none}");
    }
    // Two on a line are listed apart; none is inside another's tag.
    assert_eq!(
        scan("TODO: a HACK: b TODO(HACK: x): c"),
        [
            (0, 0, 4, "TODO: a".to_owned()),
            (0, 8, 12, "HACK: b".to_owned()),
            (0, 16, 20, "TODO(HACK: x): c".to_owned()),
        ]
    );
    assert_eq!(Keywords::default().scan("TODO: a"), []);
}

#[test]
fn a_scan_is_bounded_and_linear() {
    let long = format!("TODO: {}\u{7}", "é\t".repeat(1_000));
    let hits = keywords().scan(&long);
    assert!(hits[0].label.chars().count() <= MAX_LABEL_CHARS);
    assert!(!hits[0].label.contains(char::is_control));
    assert_eq!(
        keywords()
            .scan(&"TODO: a\n".repeat(MAX_FILE_ITEMS + 5))
            .len(),
        MAX_FILE_ITEMS
    );
    // Quadratic, these would take minutes.
    let started = std::time::Instant::now();
    assert_eq!(keywords().scan(&"TODO(".repeat(400_000)), []);
    let many = "*a".repeat(2_000);
    assert!(!Globs::new([many.as_str()]).match_path(&"a".repeat(1_500)));
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn globs_match_names_paths_and_folders() {
    let globs = Globs::new([
        "target",
        "*.min.js",
        "/docs/*.md",
        "a/**/z",
        "?.tmp",
        "gen/",
        " ",
    ]);
    for out in [
        "target",
        "x/target",
        "x/y.min.js",
        "docs/a.md",
        "a/z",
        "a/b/c/z",
        "x/é.tmp",
        "x/gen",
    ] {
        assert!(globs.match_path(out), "{out}");
    }
    for kept in [
        "targets",
        "x/docs/a.md",
        "docs/x/a.md",
        "b/a/z",
        "ab.tmp",
        "x",
    ] {
        assert!(!globs.match_path(kept), "{kept}");
    }
    // A file in a folder that is left out is too.
    assert!(globs.excludes("x/target/debug/a.rs") && globs.excludes("a/z/b"));
    assert!(!globs.excludes("src/a.rs"));
}

#[test]
fn results_keep_the_ids_of_what_is_still_there() {
    let key = |path: &str| FileKey {
        root: "/work/".to_owned(),
        path: path.to_owned(),
    };
    assert_eq!(key("a/b").guest_path(), "/work/a/b");
    let hits = |text: &str| -> Vec<Hit> { keywords().scan(text) };
    let mut results = Results::default();
    results.replace(
        vec![
            (key("b"), hits("TODO: x\nTODO: x")),
            (key("a"), hits("HACK: y")),
        ],
        false,
    );
    let paths: Vec<&str> = results.files().map(|(key, _)| key.path.as_str()).collect();
    assert_eq!((paths, results.len()), (vec!["a", "b"], 3));
    let ids = |results: &Results, path: &str| -> Vec<u64> {
        let (_, file) = results.files().find(|(at, _)| at.path == path).unwrap();
        file.items.iter().map(|item| item.id).collect()
    };
    let before = ids(&results, "b");
    // Moved down, with one new between.
    results.update(vec![(key("b"), hits("\nTODO: x\nFIXME: n\nTODO: x"))]);
    let after = ids(&results, "b");
    assert_eq!([after[0], after[2]], before[..]);
    assert!(!before.contains(&after[1]));
    let (at, item) = results.find(after[2]).unwrap();
    assert_eq!((at.path.as_str(), item.unwrap().hit.line), ("b", 3));
    results.update(vec![(key("a"), Vec::new())]);
    assert_eq!((results.files().len(), results.len()), (1, 3));
    assert_eq!(results.find(u64::MAX), None);
}

#[test]
fn what_an_unfinished_scan_left_waits_for_the_next_change() {
    let files = |names: &[&str]| -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    };
    let mut pending = Pending::default();
    assert!(!pending.is_ready());
    // Cancelled or failed, the files aren't scanned again until something changes.
    pending.hold(Some(files(&["a"])));
    assert!(!pending.is_ready());
    pending.add(["b".to_owned()]);
    assert!(pending.is_ready());
    assert_eq!(pending.take(), Some(files(&["a", "b"])));
    assert!(!pending.is_ready());
    // A full scan stays a full one, also with what was saved while it ran.
    pending.add(["c".to_owned()]);
    pending.hold(None);
    assert!(!pending.is_ready());
    pending.add(["d".to_owned()]);
    assert!(pending.is_ready());
    assert_eq!(pending.take(), None);
    // Too many saved files are every file.
    pending.add((0..=MAX_SAVED).map(|n| n.to_string()));
    assert_eq!(pending.take(), None);
}

#[test]
fn a_batch_makes_room_before_it_fills_it() {
    let many = |count: usize| keywords().scan(&"TODO: x\n".repeat(count));
    let key = |path: String| FileKey {
        root: "/work".to_owned(),
        path,
    };
    let full = MAX_ITEMS / MAX_FILE_ITEMS;
    let mut results = Results::default();
    let found = (0..full).map(|n| (key(format!("{n:02}")), many(MAX_FILE_ITEMS)));
    let mut found: Vec<_> = found.collect();
    found[0].1.truncate(MAX_FILE_ITEMS - 100);
    found.push((key("z".to_owned()), many(100)));
    results.replace(found, false);
    assert_eq!(results.len(), MAX_ITEMS);
    // The first gains what the last loses: all of it is kept.
    results.update(vec![
        (key("00".to_owned()), many(MAX_FILE_ITEMS)),
        (key("z".to_owned()), Vec::new()),
    ]);
    assert_eq!((results.len(), results.truncated), (MAX_ITEMS, false));
}

/// A job that is never cancelled.
struct Steady;

impl walk::Job for Steady {
    fn cancelled(&mut self) -> bool {
        false
    }

    fn progress(&mut self, _: &walk::Found) {}
}

/// An empty folder of this process's own, removed when dropped.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("todos-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Looks in each of `files`, written here first, as a batch of saved files is.
    fn look(&self, files: &[(&str, &[u8])]) -> walk::Found {
        let wanted = walk::Wanted {
            keywords: keywords(),
            exclude: Globs::default(),
        };
        let mut found = walk::Found::default();
        let root = self.0.to_str().unwrap();
        for (name, contents) in files {
            fs::write(self.0.join(name), contents).unwrap();
            let flow = walk::one(root, name, &wanted, &mut found, &mut Steady);
            assert!(flow.is_continue(), "{name}");
        }
        found
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_batch_past_the_cap_still_says_what_every_file_has() {
    let folder = Folder::new("cap");
    let full = "TODO: x\n".repeat(MAX_FILE_ITEMS);
    let names: Vec<String> = (0..=MAX_ITEMS / MAX_FILE_ITEMS)
        .map(|n| format!("{n:02}"))
        .collect();
    let mut files: Vec<(&str, &[u8])> = (names.iter())
        .map(|name| (name.as_str(), full.as_bytes()))
        .collect();
    files.push(("emptied", b"nothing left\n"));
    let found = folder.look(&files);
    assert!(found.truncated);
    assert_eq!(found.items, MAX_ITEMS);
    // One replacement a file, empty for the one there was no room for and the one emptied.
    assert_eq!(found.files.len(), files.len());
    assert!(found.files[names.len() - 1].1.is_empty());
    assert!(found.files[names.len()].1.is_empty());
}

/// A file's path, and `(line, start, label)` of each of its hits.
type Place<'a> = (&'a str, Vec<(u32, u32, &'a str)>);

#[test]
fn lines_and_columns_are_the_editors() {
    let utf16: Vec<u8> = ([0xfeff].into_iter())
        .chain("é\nTODO: wide".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let folder = Folder::new("decoding");
    let found = folder.look(&[
        ("mac", b"x\rTODO: lone\r"),
        // `café TODO:` in windows-1252.
        (
            "latin",
            b"// un caf\xe9, d\xe9j\xe0 vu\n\xe9 TODO: legacy\n",
        ),
        ("wide", &utf16),
        ("data", b"TODO: data\0\n"),
    ]);
    let places: Vec<Place> = (found.files.iter())
        .map(|(key, hits)| {
            let hits = hits.iter();
            let hits = hits.map(|hit| (hit.line, hit.start, hit.label.as_str()));
            (key.path.as_str(), hits.collect())
        })
        .collect();
    assert_eq!(
        places,
        [
            ("mac", vec![(1, 0, "TODO: lone")]),
            ("latin", vec![(1, 3, "TODO: legacy")]),
            ("wide", vec![(1, 0, "TODO: wide")]),
            ("data", vec![]),
        ]
    );
}
