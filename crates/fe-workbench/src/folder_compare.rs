//! Comparing two folders: their files, as quick open lists them
//! ([`FinderIndex::walk`]), paired by relative path into added, deleted and
//! modified, the identical ones counted. A renamed file is a deletion and an
//! addition: renames aren't detected.

use std::{
    collections::BTreeSet,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use fe_git::ChangeKind;
use fe_project::FinderIndex;

use crate::quickfix_fill::open_regular_match;

/// The most files either folder may hold.
pub(crate) const MAX_FILES: usize = 20_000;

/// The bytes of each file held at a time while comparing a pair.
const CHUNK: u64 = 64 * 1024;

/// How often a walk under way looks for a cancel.
const POLL: Duration = Duration::from_millis(10);

/// A file that differs between the folders.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Relative to both folders.
    pub(crate) path: PathBuf,
    /// [`ChangeKind::Added`] (only on the right), [`ChangeKind::Deleted`]
    /// (only on the left) or [`ChangeKind::Modified`].
    pub(crate) kind: ChangeKind,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Comparison {
    /// In path order.
    pub(crate) entries: Vec<Entry>,
    /// The files on both sides with the same bytes.
    pub(crate) identical: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CompareError {
    /// A folder holds more than [`MAX_FILES`] files.
    TooManyFiles,
    Cancelled,
}

/// Compares folder `left` with folder `right`, stopping once `cancel` is set.
/// Ignored files and symlinks are left out, as the walk leaves them. A pair
/// that can't be read is listed as modified, since it isn't known to be the
/// same. A folder that can't be reached has no files.
///
/// Reads the disk: for the background executor.
pub(crate) fn compare_folders(
    left: &Path,
    right: &Path,
    cancel: &AtomicBool,
) -> Result<Comparison, CompareError> {
    // Resolved once, so that the files read are under the folders walked.
    let resolve = |root: &Path| dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let (left, right) = (resolve(left), resolve(right));
    let before = files(&left, cancel)?;
    let after = files(&right, cancel)?;
    let mut comparison = Comparison {
        entries: Vec::new(),
        identical: 0,
    };
    for path in before.union(&after) {
        check(cancel)?;
        let kind = if !after.contains(path) {
            ChangeKind::Deleted
        } else if !before.contains(path) {
            ChangeKind::Added
        } else {
            let same = same_bytes((&left, &right), path, cancel);
            // A read cut short by a cancel says nothing about the pair.
            check(cancel)?;
            if matches!(same, Ok(true)) {
                comparison.identical += 1;
                continue;
            }
            ChangeKind::Modified
        };
        comparison.entries.push(Entry {
            path: path.clone(),
            kind,
        });
    }
    Ok(comparison)
}

fn check(cancel: &AtomicBool) -> Result<(), CompareError> {
    if cancel.load(Ordering::Relaxed) {
        Err(CompareError::Cancelled)
    } else {
        Ok(())
    }
}

/// The files under `root`, relative to it, the walk stopped once there are
/// too many.
fn files(root: &Path, cancel: &AtomicBool) -> Result<BTreeSet<PathBuf>, CompareError> {
    check(cancel)?;
    // The walk's own flag, so that going over the limit leaves `cancel` unset.
    let stop = Arc::new(AtomicBool::new(false));
    let mut files = BTreeSet::new();
    forwarding(cancel, &stop, || {
        FinderIndex::walk(root, stop.clone(), |batch| {
            files.extend(batch);
            if files.len() > MAX_FILES {
                stop.store(true, Ordering::Relaxed);
            }
        });
    });
    check(cancel)?;
    if files.len() > MAX_FILES {
        return Err(CompareError::TooManyFiles);
    }
    Ok(files)
}

/// Runs `work`, setting `stop` soon after `cancel` is set: a walk looks at
/// its flag at every entry, but calls back only with files.
fn forwarding(cancel: &AtomicBool, stop: &AtomicBool, work: impl FnOnce()) {
    let (done, finished) = mpsc::channel::<()>();
    thread::scope(|scope| {
        scope.spawn(move || {
            while finished.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
                if cancel.load(Ordering::Relaxed) {
                    stop.store(true, Ordering::Relaxed);
                }
            }
        });
        // Dropped once `work` returns or panics, which ends the thread.
        let _done = done;
        work();
    });
}

/// Whether the files at `path` under both roots hold the same bytes: by
/// length, then a chunk of each at a time. `false` once `cancel` is set.
///
/// Each is opened as search opens a file, so that one since swapped for a
/// FIFO isn't waited on, nor a symlink on the way to it followed.
fn same_bytes((left, right): (&Path, &Path), path: &Path, cancel: &AtomicBool) -> io::Result<bool> {
    let mut left = open_regular_match(left, &left.join(path))?;
    let mut right = open_regular_match(right, &right.join(path))?;
    if left.metadata()?.len() != right.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (Vec::new(), Vec::new());
    while !cancel.load(Ordering::Relaxed) {
        a.clear();
        b.clear();
        left.by_ref().take(CHUNK).read_to_end(&mut a)?;
        right.by_ref().take(CHUNK).read_to_end(&mut b)?;
        if a != b {
            return Ok(false);
        }
        if a.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "folder_compare_tests.rs"]
mod folder_compare_tests;
