//! `build_chunks` and `extract_all_chunks`: chunks of a whole project, or
//! of given files, on the symbol build's pipeline.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use fe_nav::{
    BuildOptions, FileChunks, MAX_BATCH_FILES, Skipped, build_chunks, extract_all_chunks,
    extract_chunks,
};

/// Rust files, more than a batch of them, Python, markdown, an image and an
/// ignored folder.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &[u8]| {
        let path = dir.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    for n in 0..MAX_BATCH_FILES + 10 {
        write(&format!("src/f{n:04}.rs"), b"/// Doc.\nfn run() {}\n");
    }
    write("tool.py", b"def main():\n    pass\n");
    write("README.md", b"# Title\n\nText.\n\n## Part\n\nMore.\n");
    write("logo.png", b"\x89PNG\r\n\x1a\n\0\0\0");
    write(".gitignore", b"ignored/\n");
    write("ignored/hidden.rs", b"fn hidden() {}\n");
    dir
}

/// The chunked files of [`project`], sorted.
fn expected_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = (0..MAX_BATCH_FILES + 10)
        .map(|n| PathBuf::from(format!("src/f{n:04}.rs")))
        .chain(["README.md".into(), "tool.py".into()])
        .collect();
    paths.sort();
    paths
}

/// Every file's chunks from a build with `threads`, sorted by path.
fn built(root: &Path, threads: usize) -> Vec<FileChunks> {
    let mut files = Vec::new();
    build_chunks(
        root,
        &BuildOptions { threads },
        Arc::new(AtomicBool::new(false)),
        |batch| files.extend(batch),
    );
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    files
}

#[test]
fn builds_every_chunk_file() {
    let dir = project();
    let mut files = Vec::new();
    let summary = build_chunks(
        dir.path(),
        &BuildOptions::default(),
        Arc::new(AtomicBool::new(false)),
        |batch| {
            assert!(batch.len() <= MAX_BATCH_FILES, "{}", batch.len());
            files.extend(batch);
        },
    );
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    let paths: Vec<_> = files.iter().map(|file| file.rel.clone()).collect();
    assert_eq!(paths, expected_paths());
    for file in &files {
        assert_eq!(Ok(file), extract_chunks(dir.path(), &file.rel).as_ref());
        assert!(!file.chunks.is_empty(), "{:?}", file.rel);
    }
    assert!(!summary.cancelled);
    assert_eq!(summary.files_indexed, files.len());
    assert_eq!(
        summary.files_seen,
        summary.files_indexed + summary.skipped.total()
    );
    assert_eq!(
        summary.symbols,
        files.iter().map(|file| file.chunks.len()).sum::<usize>()
    );
}

#[test]
fn extract_all_chunks_in_order_and_cancelled() {
    let dir = project();
    let root = dir.path().canonicalize().unwrap();
    let paths: Vec<PathBuf> = ["tool.py", "logo.png", "src/f0001.rs", "README.md"]
        .map(PathBuf::from)
        .into();
    for threads in [1, 4] {
        let extracted = extract_all_chunks(&root, &paths, threads, &AtomicBool::new(false));
        let files: Vec<_> = extracted.files.iter().map(|file| &file.rel).collect();
        assert_eq!(files, [&paths[0], &paths[2], &paths[3]]);
        assert_eq!(extracted.failed, [(paths[1].clone(), Skipped::Unsupported)]);
    }
    let cancelled = extract_all_chunks(&root, &paths, 4, &AtomicBool::new(true));
    assert!(cancelled.files.is_empty() && cancelled.failed.is_empty());
}

#[test]
fn threads_one_and_many_agree() {
    let dir = project();
    let one = built(dir.path(), 1);
    assert_eq!(one.len(), expected_paths().len());
    assert_eq!(one, built(dir.path(), 4));
}
