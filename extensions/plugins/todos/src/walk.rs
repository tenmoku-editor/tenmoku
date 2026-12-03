// SPDX-License-Identifier: Apache-2.0

//! The job's walk of a project's folder, through the folders the host preopened. It follows no
//! links, so it ends and stays in the folder, reads regular files only, and asks whether the job
//! is cancelled before each one.

use std::fs::{self, File};
use std::io::Read as _;
use std::ops::ControlFlow;
use std::path::Path;

use crate::todos_core::{FileKey, Globs, Hit, Keywords, MAX_ITEMS};

/// The largest file read: a bigger one is generated, or data.
const MAX_FILE_BYTES: u64 = 2 << 20;
/// How much of a file is looked at for a NUL, which says it isn't text.
const BINARY_PREFIX: usize = 8 << 10;

/// What a project's settings say.
pub struct Wanted {
    pub keywords: Keywords,
    pub exclude: Globs,
}

/// The job the walk is of.
pub trait Job {
    /// Whether to stop.
    fn cancelled(&mut self) -> bool;
    /// Told after each file read.
    fn progress(&mut self, found: &Found);
}

/// What the walk has found.
#[derive(Default)]
pub struct Found {
    pub files: Vec<(FileKey, Vec<Hit>)>,
    /// The files read.
    pub read: u64,
    pub items: usize,
    /// Whether there is more than [`MAX_ITEMS`].
    pub truncated: bool,
}

/// Breaks when the job is to stop: cancelled, or [`MAX_ITEMS`] found.
type Flow = ControlFlow<()>;

/// Looks in every file under `root` that isn't left out, in path order. A folder that is another
/// of `roots` is that one's.
pub fn walk(
    root: &str,
    roots: &[String],
    wanted: &Wanted,
    found: &mut Found,
    job: &mut dyn Job,
) -> Flow {
    // Paths from `root`, the next on top: files with a None.
    let mut stack = vec![(String::new(), true)];
    while let Some((path, is_dir)) = stack.pop() {
        if job.cancelled() {
            return Flow::Break(());
        }
        let full = join(root, &path);
        if !is_dir {
            file(root, path, &full, wanted, found, job)?;
            continue;
        }
        // Another root's, or a folder gone or unreadable: nothing here.
        if !path.is_empty() && roots.iter().any(|other| same(other, &full)) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&full) else {
            continue;
        };
        let mut below = Vec::new();
        for entry in entries {
            if job.cancelled() {
                return Flow::Break(());
            }
            let Ok(entry) = entry else { continue };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let path = match path.is_empty() {
                true => name,
                false => format!("{path}/{name}"),
            };
            if (kind.is_dir() || kind.is_file()) && !wanted.exclude.match_path(&path) {
                below.push((path, kind.is_dir()));
            }
        }
        below.sort_unstable_by(|a, b| b.cmp(a));
        stack.append(&mut below);
    }
    Flow::Continue(())
}

/// Looks in the one file at `path` under `root`, which has none when it is gone, left out, or not
/// a file the walk reaches.
pub fn one(root: &str, path: &str, wanted: &Wanted, found: &mut Found, job: &mut dyn Job) -> Flow {
    if job.cancelled() {
        return Flow::Break(());
    }
    let reached = !wanted.exclude.excludes(path) && is_plain(root, path);
    let before = found.files.len();
    if reached {
        file(root, path.to_owned(), &join(root, path), wanted, found, job)?;
    }
    if found.files.len() == before {
        let key = FileKey {
            root: root.to_owned(),
            path: path.to_owned(),
        };
        found.files.push((key, Vec::new()));
    }
    Flow::Continue(())
}

/// Whether `path` under `root` is a regular file, in folders that are no links.
fn is_plain(root: &str, path: &str) -> bool {
    let is = |path: &str, file: bool| {
        fs::symlink_metadata(join(root, path)).is_ok_and(|meta| match file {
            true => meta.is_file(),
            false => meta.is_dir(),
        })
    };
    path.match_indices('/')
        .all(|(at, _)| is(&path[..at], false))
        && is(path, true)
}

fn file(
    root: &str,
    path: String,
    full: &str,
    wanted: &Wanted,
    found: &mut Found,
    job: &mut dyn Job,
) -> Flow {
    if let Some(text) = read(Path::new(full)) {
        found.read += 1;
        let mut hits = wanted.keywords.scan(&text);
        let room = MAX_ITEMS - found.items;
        if hits.len() > room {
            hits.truncate(room);
            found.truncated = true;
        }
        if !hits.is_empty() {
            found.items += hits.len();
            let root = root.to_owned();
            found.files.push((FileKey { root, path }, hits));
        }
        job.progress(found);
    }
    match found.truncated {
        true => Flow::Break(()),
        false => Flow::Continue(()),
    }
}

/// The text of the file at `path`, as the editor reads it; none for one too big, or not text.
fn read(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    let prefix = &bytes[..bytes.len().min(BINARY_PREFIX)];
    if bytes.len() as u64 > MAX_FILE_BYTES || prefix.contains(&0) {
        return None;
    }
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
    // The editor's first line starts after the mark.
    Some(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

fn join(root: &str, path: &str) -> String {
    match path {
        "" => root.to_owned(),
        path => format!("{}/{path}", root.trim_end_matches('/')),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}
