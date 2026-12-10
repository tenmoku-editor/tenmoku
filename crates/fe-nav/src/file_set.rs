//! The file-set upkeep [`crate::SymbolIndex`] and [`crate::CodeIndex`]
//! share: which files exist and aren't ignored, as a [`FinderIndex`] kept
//! current from watcher batches, and which of them an index must extract
//! again.

use std::{
    collections::HashMap,
    fmt, fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use fe_project::{FileSetDelta, FinderIndex, FsChange};

use crate::Skipped;

/// The files a watcher batch, or the end of a build, asks to extract
/// again: from [`crate::SymbolIndex::plan`] or [`crate::SymbolIndex::finish`],
/// or [`crate::CodeIndex`]'s.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reindex {
    /// Relative to the root, sorted: each is new or changed, and its
    /// language is one the index reads (has definitions, or is chunked).
    pub extract: Vec<PathBuf>,
}

/// A file's length and modification time, as it was read.
pub(crate) type FileState = (u64, Option<SystemTime>);

/// The files that exist and aren't ignored, as watcher batches report
/// them.
pub(crate) struct FileSet(FinderIndex);

impl fmt::Debug for FileSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (files, complete) = self.0.progress();
        f.debug_struct("FileSet")
            .field("files", &files)
            .field("complete", &complete)
            .finish()
    }
}

impl FileSet {
    pub(crate) fn new(root: &Path) -> Self {
        Self(FinderIndex::new(root))
    }

    /// The root as resolved once, when the set was made: canonical, as
    /// watchers report paths.
    pub(crate) fn root_path(&self) -> &Path {
        self.0.root_path()
    }

    /// Adds the files a build handed over.
    pub(crate) fn extend(&mut self, rels: impl IntoIterator<Item = PathBuf>) {
        self.0.extend(rels);
    }

    /// Ends the build, giving what batches planned meanwhile changed.
    pub(crate) fn finish(&mut self) -> FileSetDelta {
        self.0.finish()
    }

    /// Applies a watcher batch, as [`FinderIndex::apply`] does.
    pub(crate) fn apply(&mut self, changes: &[FsChange]) -> FileSetDelta {
        self.0.apply(changes)
    }

    /// What `delta` asks of an index whose files are `indexed`, by relative
    /// path to file id: the ids of the files it removed, sorted, and the
    /// files to extract again. Those are the files it added or changed
    /// whose language `reads` takes, and which aren't indexed (or were
    /// removed) or whose length or modification time on disk differs from
    /// what `state` says was read.
    ///
    /// A rescan's delta also removes every indexed file the walk didn't
    /// find, whether or not the file set held it: the repair for anything
    /// missed.
    pub(crate) fn reindex(
        &self,
        delta: FileSetDelta,
        indexed: &HashMap<Arc<Path>, u32>,
        state: impl Fn(u32) -> FileState,
        reads: impl Fn(&Path) -> bool,
    ) -> (Vec<u32>, Reindex) {
        let mut removed: Vec<u32> = (delta.removed.iter())
            .filter_map(|rel| indexed.get(rel.as_path()).copied())
            .collect();
        if delta.rescanned {
            removed.extend(
                (indexed.iter())
                    .filter(|(rel, _)| !self.0.contains(rel))
                    .map(|(_, &id)| id),
            );
        }
        removed.sort_unstable();
        removed.dedup();
        let root = self.0.root_path();
        let extract = (delta.present.into_iter())
            .filter(|rel| {
                let kept = (indexed.get(rel.as_path()))
                    .filter(|id| removed.binary_search(id).is_err())
                    .map(|&id| state(id));
                reads(rel) && kept.is_none_or(|kept| disk_state(root, rel) != Some(kept))
            })
            .collect();
        (removed, Reindex { extract })
    }

    /// Sorts a [`Reindex`]'s extraction results for an index whose files
    /// are `indexed`: the ids of the files to drop, sorted, and the files to
    /// put in. A file that failed is dropped; so is one the set no longer
    /// holds, because a batch planned since removed it, so a late result
    /// can't bring it back.
    pub(crate) fn admit<T>(
        &self,
        files: Vec<T>,
        failed: &[(PathBuf, Skipped)],
        indexed: &HashMap<Arc<Path>, u32>,
        rel: impl Fn(&T) -> &Path,
    ) -> (Vec<u32>, Vec<T>) {
        let mut dead: Vec<u32> = (failed.iter())
            .filter_map(|(rel, _)| indexed.get(rel.as_path()).copied())
            .collect();
        let mut kept = Vec::with_capacity(files.len());
        for file in files {
            if self.0.contains(rel(&file)) {
                kept.push(file);
            } else if let Some(&id) = indexed.get(rel(&file)) {
                dead.push(id);
            }
        }
        dead.sort_unstable();
        dead.dedup();
        (dead, kept)
    }
}

/// The length and modification time of the regular file `root/rel`, as an
/// extraction records them, or `None` if it isn't one.
fn disk_state(root: &Path, rel: &Path) -> Option<FileState> {
    let metadata = fs::symlink_metadata(root.join(rel)).ok()?;
    metadata
        .is_file()
        .then(|| (metadata.len(), metadata.modified().ok()))
}
