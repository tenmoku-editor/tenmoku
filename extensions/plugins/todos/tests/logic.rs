// SPDX-License-Identifier: Apache-2.0

//! What needs no host, natively: these run under `cargo test` here (`cargo test --manifest-path
//! extensions/plugins/todos/Cargo.toml`) and in the workspace's own test run, which declares this
//! file from `crates/fe-workbench/tests/first_party_todos.rs`.

#[path = "../src/todos_core.rs"]
// The workspace lints unreachable `pub`; not all of it is used here.
#[allow(dead_code, unreachable_pub)]
mod todos_core;

use todos_core::{FileKey, Globs, Hit, Keywords, MAX_FILE_ITEMS, MAX_LABEL_CHARS, Results};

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
    results.set(key("b"), hits("\nTODO: x\nFIXME: n\nTODO: x"));
    let after = ids(&results, "b");
    assert_eq!([after[0], after[2]], before[..]);
    assert!(!before.contains(&after[1]));
    let (at, item) = results.find(after[2]).unwrap();
    assert_eq!((at.path.as_str(), item.unwrap().hit.line), ("b", 3));
    results.set(key("a"), Vec::new());
    assert_eq!((results.files().len(), results.len()), (1, 3));
    assert_eq!(results.find(u64::MAX), None);
}
