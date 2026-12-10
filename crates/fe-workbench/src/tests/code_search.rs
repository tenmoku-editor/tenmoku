//! The workbench's code index: built on the first `CodeSearch::start`,
//! kept current from watcher batches, started over on a new root, and the
//! hits' previews.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use fe_project::FsChange;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::{open_root, panel};
use crate::{
    Workbench,
    code_search::{CodeAnswer, CodeSearch, CodeSearchHit, CodeSearchOptions},
};

/// A project of `files`, and its root, resolved as the watcher reports it.
fn project(files: &[(&str, &[u8])]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for (rel, text) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    (dir, root)
}

const SPLINES: &[u8] = b"/// Reticulates the splines before the llama arrives.\n\
pub fn reticulate() {}\n";

const OTHER: &[u8] = b"/// Counts the sheep in the meadow.\npub fn count_sheep() {}\n";

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn builds(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    workbench.read_with(cx, |workbench, _| workbench.code_search.live.builds)
}

fn progress(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<(usize, bool)> {
    workbench.read_with(cx, |workbench, _| workbench.code_search.live.progress())
}

/// Starts the build, if it hasn't, and settles; true with a root.
fn start(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    let ready = workbench.update(cx, |workbench, cx| workbench.code_search.start(cx));
    settle(cx);
    ready.is_some()
}

fn search(workbench: &Entity<Workbench>, question: &str, cx: &mut VisualTestContext) -> CodeAnswer {
    let task = workbench.read_with(cx, |workbench, cx| {
        let cancel = Arc::new(AtomicBool::new(false));
        let options = CodeSearchOptions::default();
        (workbench.code_search).search(question.to_owned(), options, cancel, cx)
    });
    cx.foreground_executor().block_test(task)
}

/// The names of the hits for `question`, best first.
fn found(workbench: &Entity<Workbench>, question: &str, cx: &mut VisualTestContext) -> Vec<String> {
    (search(workbench, question, cx).hits.into_iter())
        .filter_map(|hit| hit.name)
        .collect()
}

/// Delivers a watcher batch naming `path` through the project panel.
fn deliver(workbench: &Entity<Workbench>, path: &Path, cx: &mut VisualTestContext) {
    let panel = panel(workbench, cx);
    let changes = [FsChange::Path(path.to_owned())];
    panel.update(cx, |panel, cx| panel.apply_fs_changes(&changes, cx));
}

#[gpui::test]
fn built_on_first_start_only(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/splines.rs", SPLINES), ("src/sheep.rs", OTHER)]);
    let (workbench, cx) = open_root(cx, &root);
    settle(cx);
    assert_eq!(builds(&workbench, cx), 0, "no build from Workbench::new");
    assert_eq!(progress(&workbench, cx), None);
    let answer = search(&workbench, "splines llama", cx);
    assert_eq!(answer, CodeAnswer::default(), "nothing before it's built");

    assert!(start(&workbench, cx));
    assert_eq!(builds(&workbench, cx), 1);
    assert_eq!(progress(&workbench, cx), Some((2, true)));
    let answer = search(&workbench, "splines llama", cx);
    assert!(answer.complete);
    assert!(!answer.capped);
    assert_eq!(answer.indexed, 2);
    let hit = &answer.hits[0];
    assert_eq!(hit.name.as_deref(), Some("reticulate"));
    assert_eq!(hit.rel, Path::new("src/splines.rs"));
    assert_eq!(hit.rows, 0..2);
    assert_eq!(hit.matched, ["spline", "llama"]);
    assert!(
        answer
            .hits
            .iter()
            .all(|hit| hit.rel != Path::new("src/sheep.rs")),
        "{answer:?}"
    );

    // A second start builds nothing more.
    assert!(start(&workbench, cx));
    assert_eq!(builds(&workbench, cx), 1);
}

#[gpui::test]
fn watcher_batches_keep_it_current(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/splines.rs", SPLINES), ("src/sheep.rs", OTHER)]);
    let (workbench, cx) = open_root(cx, &root);
    settle(cx);
    assert!(start(&workbench, cx));
    assert_eq!(found(&workbench, "sheep meadow", cx), ["count_sheep"]);

    // An edit on disk, once its batch is delivered.
    let sheep = root.join("src/sheep.rs");
    fs::write(
        &sheep,
        "/// Shears the goats on the hillside.\npub fn shear_goats() {}\n",
    )
    .unwrap();
    deliver(&workbench, &sheep, cx);
    settle(cx);
    assert_eq!(found(&workbench, "goats hillside", cx), ["shear_goats"]);
    // Its path still says sheep; its old text is gone.
    assert_eq!(found(&workbench, "meadow", cx), Vec::<String>::new());

    // A batch delivered while the build is held is applied after it.
    let (_other_dir, other) = project(&[("src/splines.rs", SPLINES)]);
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(other.clone(), window, cx)
        })
    });
    settle(cx);
    let (gate, wait) = async_channel::bounded::<()>(1);
    workbench.update(cx, |workbench, _| {
        workbench.code_search.live.build_gate = Some(wait)
    });
    assert!(start(&workbench, cx));
    assert_eq!(progress(&workbench, cx), Some((0, false)), "held");
    let fresh = other.join("src/fresh.rs");
    fs::write(
        &fresh,
        "/// Polishes the brass lanterns.\npub fn polish() {}\n",
    )
    .unwrap();
    deliver(&workbench, &fresh, cx);
    settle(cx);
    assert_eq!(
        workbench.read_with(cx, |workbench, _| workbench.code_search.live.held()),
        1,
        "held while it builds"
    );
    drop(gate);
    settle(cx);
    assert_eq!(
        workbench.read_with(cx, |workbench, _| workbench.code_search.live.held()),
        0,
        "applied once built"
    );
    assert_eq!(progress(&workbench, cx), Some((2, true)));
    assert_eq!(found(&workbench, "brass lanterns", cx), ["polish"]);
    assert_eq!(builds(&workbench, cx), 2);
}

#[gpui::test]
fn root_change_starts_over(cx: &mut TestAppContext) {
    let (_dir, root) = project(&[("src/splines.rs", SPLINES)]);
    let (_other_dir, other) = project(&[("lib.rs", OTHER)]);
    let (workbench, cx) = open_root(cx, &root);
    settle(cx);
    assert!(start(&workbench, cx));
    assert_eq!(found(&workbench, "splines llama", cx), ["reticulate"]);

    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(other.clone(), window, cx)
        })
    });
    settle(cx);
    assert_eq!(progress(&workbench, cx), None, "not built until started");
    assert_eq!(
        search(&workbench, "splines llama", cx),
        CodeAnswer::default()
    );

    assert!(start(&workbench, cx));
    assert_eq!(builds(&workbench, cx), 2);
    let answer = search(&workbench, "splines llama", cx);
    assert!(answer.complete);
    assert_eq!(answer.indexed, 1);
    assert_eq!(answer.hits, [], "nothing from the old root");
    assert_eq!(found(&workbench, "sheep meadow", cx), ["count_sheep"]);
}

#[gpui::test]
fn previews_read_only_the_hits_asked(cx: &mut TestAppContext) {
    // Not UTF-8, so the editor reads it as windows-1252: 0xE9 is é.
    let latin =
        b"/// Brews coffee for the night shift.\npub fn brew_coffee() {\n\n    let name = \"caf\xe9\";\n}\n";
    let (_dir, root) = project(&[("src/cafe.rs", latin), ("src/sheep.rs", OTHER)]);
    let (workbench, cx) = open_root(cx, &root);
    settle(cx);
    assert!(start(&workbench, cx));
    let answer = search(&workbench, "night shift", cx);
    let hit = (answer.hits.iter())
        .find(|hit| hit.name.as_deref() == Some("brew_coffee"))
        .unwrap_or_else(|| panic!("{answer:?}"))
        .clone();

    let preview = |hits: &[CodeSearchHit], rows, cx: &mut VisualTestContext| {
        let task = cx.update(|_, cx| CodeSearch::preview(&root, hits, rows, cx));
        cx.foreground_executor().block_test(task)
    };
    // Blank lines are skipped.
    assert_eq!(
        preview(std::slice::from_ref(&hit), 3, cx),
        [[
            "/// Brews coffee for the night shift.",
            "pub fn brew_coffee() {",
            "    let name = \"café\";",
        ]]
    );
    assert_eq!(preview(&[], 2, cx), Vec::<Vec<String>>::new());

    // Each hit asked for gets its own lines, a missing file none.
    let mut gone = hit.clone();
    gone.rel = PathBuf::from("src/gone.rs");
    assert_eq!(
        preview(&[gone, hit], 1, cx),
        [
            vec![],
            vec!["/// Brews coffee for the night shift.".to_owned()]
        ]
    );
}
