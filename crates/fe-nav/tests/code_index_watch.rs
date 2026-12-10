//! Keeping a `CodeIndex` current from watcher batches: `plan`, then
//! `extract_all_chunks` off the index, then `update`. The batches are made
//! up here, as a `ProjectWatcher` would send them, so nothing waits on file
//! system events.

mod common;

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use common::{built, found, hit, project, write};
use fe_nav::{BuildOptions, CodeIndex, Reindex, SearchOptions, build_chunks, extract_all_chunks};
use fe_project::FsChange;

fn changes(root: &Path, rels: &[&str]) -> Vec<FsChange> {
    rels.iter()
        .map(|rel| FsChange::Path(root.join(rel)))
        .collect()
}

fn paths(rels: &[&str]) -> Vec<PathBuf> {
    rels.iter().map(PathBuf::from).collect()
}

/// Extracts what `reindex` asks for, as the caller would off the lock,
/// and puts it in.
fn run(index: &mut CodeIndex, reindex: &Reindex) {
    let extracted = extract_all_chunks(
        index.canonical_root(),
        &reindex.extract,
        2,
        &AtomicBool::new(false),
    );
    index.update(extracted);
}

/// Every hit for `question`, as `(path, name)`.
fn all(index: &CodeIndex, question: &str) -> Vec<(String, Option<String>)> {
    let options = SearchOptions {
        limit: 1_000,
        per_file: 1_000,
        ..SearchOptions::default()
    };
    found(index, question, &options)
}

/// Whether a chunk named `name` is found by searching for it.
fn named(index: &CodeIndex, rel: &str, name: &str) -> bool {
    all(index, name).contains(&hit(rel, name))
}

#[test]
fn an_edited_file_is_searched_as_it_is_now() {
    let (_dir, root) = project();
    write(&root, "a.rs", "fn kept_thing() {}\nfn removed_thing() {}\n");
    write(&root, "b.rs", "fn other_thing() {}\n");
    let mut index = built(&root);
    assert!(named(&index, "a.rs", "removed_thing"));

    write(&root, "a.rs", "fn kept_thing() {}\nfn added_thing() {}\n");
    let reindex = index.plan(&changes(&root, &["a.rs"]));
    assert_eq!(reindex.extract, paths(&["a.rs"]));
    run(&mut index, &reindex);

    assert!(named(&index, "a.rs", "added_thing"));
    assert!(named(&index, "a.rs", "kept_thing"));
    assert!(named(&index, "b.rs", "other_thing"));
    assert!(!named(&index, "a.rs", "removed_thing"));
    assert!(all(&index, "removed").is_empty());
    assert_eq!(index.stats().chunks, 3);
    assert_eq!(index.progress(), (2, true));
}

#[test]
fn a_deleted_file_is_never_found() {
    let (_dir, root) = project();
    write(&root, "a.rs", "/// Parses tokens.\nfn lex() {}\n");
    write(&root, "gone/b.rs", "/// Parses tokens too.\nfn scan() {}\n");
    let mut index = built(&root);
    assert_eq!(all(&index, "tokens").len(), 2);

    fs::remove_dir_all(root.join("gone")).unwrap();
    let reindex = index.plan(&changes(&root, &["gone"]));
    assert_eq!(reindex, Reindex::default());
    assert_eq!(all(&index, "tokens"), [hit("a.rs", "lex")]);

    // A new file with the same words takes the freed ids; the old chunk
    // still isn't found.
    write(
        &root,
        "c.rs",
        "/// Parses tokens three.\nfn read() {}\nfn more() {}\n",
    );
    let reindex = index.plan(&changes(&root, &["c.rs"]));
    run(&mut index, &reindex);
    let mut hits = all(&index, "tokens");
    hits.sort();
    assert_eq!(hits, [hit("a.rs", "lex"), hit("c.rs", "read")]);
    assert!(all(&index, "scan").is_empty());
    assert_eq!(index.progress(), (2, true));
}

#[test]
fn deleted_files_stay_gone_when_their_ids_are_reused() {
    let (_dir, root) = project();
    // Enough chunks that dropping three files reuses their ids.
    for name in ["x", "y", "z"] {
        let mut text = String::new();
        for n in 0..1_500 {
            writeln!(text, "fn {name}_item_{n}() {{}}").unwrap();
        }
        write(&root, &format!("{name}.rs"), text);
    }
    write(&root, "keep.rs", "/// Survives.\nfn keeper() {}\n");
    let mut index = built(&root);
    assert_eq!(index.stats().chunks, 4_501);
    let terms = index.stats().terms;

    for name in ["x", "y", "z"] {
        fs::remove_file(root.join(format!("{name}.rs"))).unwrap();
    }
    index.plan(&changes(&root, &["x.rs", "y.rs", "z.rs"]));
    let stats = index.stats();
    assert_eq!((stats.files, stats.chunks), (1, 1));
    // The words only they had are gone too.
    assert!(stats.terms < terms / 10, "{stats:?} from {terms}");
    assert!(all(&index, "item").is_empty());
    assert_eq!(all(&index, "survives"), [hit("keep.rs", "keeper")]);

    write(&root, "new.rs", "fn x_item_7() {}\nfn fresh_item() {}\n");
    let reindex = index.plan(&changes(&root, &["new.rs"]));
    run(&mut index, &reindex);
    let mut hits = all(&index, "item");
    hits.sort();
    assert_eq!(
        hits,
        [hit("new.rs", "fresh_item"), hit("new.rs", "x_item_7")]
    );
    assert_eq!(all(&index, "survives"), [hit("keep.rs", "keeper")]);
}

#[test]
fn a_file_deleted_while_it_was_extracted_does_not_come_back() {
    let (_dir, root) = project();
    write(&root, "a.rs", "fn first() {}\n");
    let mut index = built(&root);

    write(&root, "a.rs", "fn first() {}\nfn second() {}\n");
    let reindex = index.plan(&changes(&root, &["a.rs"]));
    let extracted = extract_all_chunks(
        index.canonical_root(),
        &reindex.extract,
        1,
        &AtomicBool::new(false),
    );
    // Deleted, and planned, while the extraction was out.
    fs::remove_file(root.join("a.rs")).unwrap();
    assert_eq!(index.plan(&changes(&root, &["a.rs"])), Reindex::default());
    index.update(extracted);

    assert!(all(&index, "second").is_empty());
    assert!(all(&index, "first").is_empty());
    assert_eq!(index.progress(), (0, true));
    assert_eq!(index.stats().chunks, 0);
}

#[test]
fn a_batch_planned_during_the_build_waits_for_finish() {
    let (_dir, root) = project();
    write(&root, "a.rs", "fn alpha() {}\n");
    write(&root, "b.rs", "fn beta() {}\n");
    write(&root, "c.rs", "fn gamma() {}\n");
    let mut index = CodeIndex::new(&root);
    let mut planned = None;
    build_chunks(
        &root,
        &BuildOptions { threads: 1 },
        Arc::new(AtomicBool::new(false)),
        |batch| {
            index.extend(batch);
            if planned.is_none() {
                // After the first batch went in, a.rs changes and b.rs goes.
                write(&root, "a.rs", "fn alpha() {}\nfn alpha_late() {}\n");
                fs::remove_file(root.join("b.rs")).unwrap();
                planned = Some(index.plan(&changes(&root, &["a.rs", "b.rs"])));
            }
        },
    );
    assert_eq!(planned, Some(Reindex::default()));
    assert!(named(&index, "b.rs", "beta"));
    assert!(!index.is_complete());

    let reindex = index.finish();
    assert_eq!(reindex.extract, paths(&["a.rs"]));
    assert!(all(&index, "beta").is_empty());
    run(&mut index, &reindex);

    assert!(named(&index, "a.rs", "alpha_late"));
    assert!(named(&index, "c.rs", "gamma"));
    assert_eq!(index.progress(), (2, true));
}

#[test]
fn unchanged_and_unchunked_files_are_not_reextracted() {
    let (_dir, root) = project();
    write(&root, "notes.md", "# Notes\n\nSome notes.\n");
    write(&root, "data.bin", "not text\0");
    let mut index = built(&root);

    write(&root, "data.bin", "still not text\0");
    let reindex = index.plan(&changes(&root, &["notes.md", "data.bin"]));
    assert_eq!(reindex, Reindex::default());

    write(&root, "notes.md", "# Notes\n\nOther notes.\n");
    let reindex = index.plan(&[FsChange::Rescan]);
    assert_eq!(reindex.extract, paths(&["notes.md"]));
    run(&mut index, &reindex);
    assert_eq!(all(&index, "other"), [hit("notes.md", "Notes")]);
}
