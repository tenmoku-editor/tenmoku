//! Comparing two folders: their files, as quick open lists them
//! ([`FinderIndex::walk`]), paired by relative path into added, deleted and
//! modified, the identical ones counted. A renamed file is a deletion and an
//! addition: renames aren't detected.

use std::{
    collections::BTreeSet,
    fs::File,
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
use fe_project::{FinderIndex, open_file_under};
use gpui::{AsyncWindowContext, Context, PathPromptOptions, SharedString, Window};
use kiln_l10n::{tr, verbatim};

use crate::{
    Workbench,
    open::OpenOp,
    workbench::{
        open_panel_failed,
        toast::{self, Toast},
    },
};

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
    /// The folders walked, left then right, as [`resolve`] resolved them:
    /// what their files are read under again ([`open_under`]).
    pub(crate) roots: [PathBuf; 2],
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
    let (left, right) = (resolve(left), resolve(right));
    let before = files(&left, cancel)?;
    let after = files(&right, cancel)?;
    let mut comparison = Comparison {
        entries: Vec::new(),
        identical: 0,
        roots: [left.clone(), right.clone()],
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

/// `root` with its symlinks resolved, once: the files read under it
/// ([`open_under`]) are then under the folder walked, though it, or a folder
/// above it, is swapped for a symlink since.
pub(crate) fn resolve(root: &Path) -> PathBuf {
    dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// Opens file `path`, relative, under `root`, resolved ([`resolve`]), as
/// search opens a file: no symlink on the way from `/` followed, and one
/// since swapped for a FIFO not waited on. Not a regular file is an error.
pub(crate) fn open_under(root: &Path, path: &Path) -> io::Result<File> {
    let file = open_file_under(root, path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(verbatim!("not a regular file")));
    }
    Ok(file)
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

/// Whether the files at `path` under both roots, resolved, hold the same
/// bytes: by length, then a chunk of each at a time. `false` once `cancel`
/// is set. Each is opened with [`open_under`].
fn same_bytes((left, right): (&Path, &Path), path: &Path, cancel: &AtomicBool) -> io::Result<bool> {
    let mut left = open_under(left, path)?;
    let mut right = open_under(right, path)?;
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

impl Workbench {
    /// `diff.compare_folders`: the open panel asks for the left folder, then
    /// the right, as Open Folder asks for one, and the two are compared
    /// ([`Workbench::open_folder_compare`]). Cancelling either compares
    /// nothing. In a remote window it says a compare isn't available.
    pub(crate) fn pick_folders_to_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuses_compare(cx) {
            return;
        }
        cx.spawn_in(window, async move |workbench, cx| {
            let Some(left) = pick_folder(tr!("workbench-project-compare-left"), cx).await else {
                return;
            };
            let Some(right) = pick_folder(tr!("workbench-project-compare-right"), cx).await else {
                return;
            };
            (workbench.update_in(cx, |workbench, window, cx| {
                workbench.open_folder_compare(left, right, window, cx)
            }))
            .ok();
        })
        .detach();
    }
}

/// One folder from the open panel, its button titled `button`: `None` if
/// it's cancelled, or fails, which an error toast says as Open Folder's does.
async fn pick_folder(button: SharedString, cx: &mut AsyncWindowContext) -> Option<PathBuf> {
    let options = PathPromptOptions {
        prompt: Some(button),
        ..OpenOp::Folder.prompt()
    };
    let answer = cx.update(|_, cx| cx.prompt_for_paths(options)).ok()?;
    match answer.await {
        Ok(Ok(paths)) => paths?.into_iter().next(),
        Ok(Err(error)) => {
            log::warn!("the open panel failed: {error}");
            let (message, detail) = open_panel_failed(&error.to_string());
            cx.update(|_, cx| toast::show(cx, Toast::error(message).detail(detail)))
                .ok();
            None
        }
        Err(_) => None,
    }
}

#[cfg(test)]
#[path = "folder_compare_tests.rs"]
mod folder_compare_tests;
