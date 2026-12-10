//! Helpers the `CodeIndex` tests share: a temporary project, and an index
//! built from it with `build_chunks`.

// Each test binary uses its own share of these.
#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use fe_nav::{BuildOptions, CodeIndex, Reindex, SearchOptions, build_chunks};

/// A temporary project and its canonical root, as watchers report it.
pub(crate) fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    (dir, root)
}

pub(crate) fn write(root: &Path, rel: &str, text: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Builds `index` from its root with `build_chunks` and finishes it, with
/// nothing to redo.
pub(crate) fn build_into(mut index: CodeIndex) -> CodeIndex {
    let root = index.root().to_path_buf();
    build_chunks(
        &root,
        &BuildOptions { threads: 1 },
        Arc::new(AtomicBool::new(false)),
        |batch| index.extend(batch),
    );
    assert_eq!(index.finish(), Reindex::default());
    index
}

/// A finished index of `root`.
pub(crate) fn built(root: &Path) -> CodeIndex {
    build_into(CodeIndex::new(root))
}

/// Each hit for `question`, as `(path, name)`, best first.
pub(crate) fn found(
    index: &CodeIndex,
    question: &str,
    options: &SearchOptions<'_>,
) -> Vec<(String, Option<String>)> {
    (index.search(question, options).into_iter())
        .map(|hit| {
            let rel = hit.rel.to_string_lossy().replace('\\', "/");
            (rel, hit.name.map(str::to_owned))
        })
        .collect()
}

/// `(path, name)` as [`found`] gives it.
pub(crate) fn hit(rel: &str, name: &str) -> (String, Option<String>) {
    (rel.to_owned(), Some(name.to_owned()))
}
