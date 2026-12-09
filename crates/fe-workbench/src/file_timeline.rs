//! A file's timeline (design-timeline.md, part 3): its past from three
//! sources, the git commits that changed it, its local history entries and
//! the undo states of the user's edits, as one list of points, oldest first,
//! ending at **Now** (the current text, which no point is).
//!
//! [`merge`] is pure: it orders the sources' points by time (ties: commit,
//! then local history, then undo), folds a save found in both local history
//! and the undo tree into one point, and caps the commits at
//! [`git_history::LIMIT`] and the undo states at [`UNDO_LIMIT`].
//! [`Workbench::read_timeline`] gathers the sources, off the main thread
//! but for the undo tree, and [`Workbench::text_of`] reads the text at a
//! point. [`label`] and [`day`] say what a point is, for the timeline view
//! to draw.

// The timeline view (tl-04) is what reads these; until then, the tests do.
#![cfg_attr(not(test), allow(dead_code))]

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use fe_buffer::{
    Buffer, Origin, UndoTree,
    local_history::{Entry, EntryId, Reason},
};
use fe_git::{CommitInfo, FileCommit, Grant, Repo};
use fe_gpui::EditorView;
use gpui::{App, AppContext as _, Context, Entity, Task};
use kiln_l10n::tr;

use super::local_history_view::stamp;
use crate::{
    Workbench, git,
    workbench::git_commands::{commit_rows, git_history, git_untrusted},
};

/// The most undo states listed: the newest.
pub(crate) const UNDO_LIMIT: usize = 1000;

/// How far apart, in milliseconds, a local history save and an undo state
/// saved can be and still be the one save.
pub(crate) const SAME_SAVE_MS: u64 = 2000;

/// What a point was found in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A commit that changed the file, `path` being the file's (absolute)
    /// path in it.
    Commit {
        commit: Arc<CommitInfo>,
        path: PathBuf,
    },
    /// A local history entry: the text saved, or found changed on disk.
    History {
        id: EntryId,
        reason: Reason,
        /// The text's length in bytes.
        len: u64,
    },
    /// The state an undo node of the user's leaves.
    Undo {
        seq: u64,
        /// Bytes it inserted and removed.
        inserted: usize,
        removed: usize,
        /// Whether the file was saved at it.
        saved: bool,
    },
}

impl Source {
    /// Where it sorts among sources at the same time.
    fn rank(&self) -> u8 {
        match self {
            Self::Commit { .. } => 0,
            Self::History { .. } => 1,
            Self::Undo { .. } => 2,
        }
    }
}

/// One point in a file's past: one source, or a save that local history and
/// the undo tree both have (the entry first, then the undo state).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Point {
    /// When, in milliseconds since the Unix epoch: a merged save's is the
    /// entry's.
    pub at_unix_ms: u64,
    pub sources: Vec<Source>,
}

impl Point {
    fn time(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(self.at_unix_ms)
    }
}

/// A file's past, oldest first. Now, the current text, is after the last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Timeline {
    pub points: Vec<Point>,
}

/// The text at a point, or why it couldn't be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TextOf {
    Ready(String),
    Failed(String),
}

/// The points of `commits` (newest first, as [`Repo::file_log`] lists them,
/// the first [`git_history::LIMIT`] kept), every one of `entries`, and the
/// newest [`UNDO_LIMIT`] nodes of `tree` but its current state's (which is
/// Now), in time order: at the same time, commits first, then entries, then
/// undo states, each source's oldest first (`commits` and `entries`, newest
/// first, are taken in reverse). A [`Reason::Saved`] entry within [`SAME_SAVE_MS`] of
/// an undo node saved at is one point with both, each matched once, the
/// nearest first.
pub(crate) fn merge(commits: Vec<FileCommit>, entries: Vec<Entry>, tree: &UndoTree) -> Timeline {
    let mut points: Vec<Point> = (commits.into_iter().take(git_history::LIMIT).rev())
        .map(|commit| Point {
            at_unix_ms: u64::try_from(commit.commit.time).unwrap_or(0) * 1000,
            sources: vec![Source::Commit {
                commit: commit.commit,
                path: commit.path,
            }],
        })
        .collect();
    let undos: Vec<_> = (tree.nodes.iter())
        .filter(|node| node.seq != tree.current)
        .collect();
    let undos = &undos[undos.len().saturating_sub(UNDO_LIMIT)..];
    let mut undo_points: Vec<Option<Point>> = (undos.iter())
        .map(|node| {
            Some(Point {
                at_unix_ms: node.at_unix_ms,
                sources: vec![Source::Undo {
                    seq: node.seq,
                    inserted: node.inserted,
                    removed: node.removed,
                    saved: !node.saves.is_empty(),
                }],
            })
        })
        .collect();
    let mut entries: Vec<(u64, Entry)> = (entries.into_iter())
        .map(|entry| (millis(entry.time), entry))
        .collect();
    // Oldest first, so the sort below keeps ties so.
    entries.reverse();
    entries.sort_by_key(|(at, _)| *at);
    for (at, entry) in entries {
        let mut point = Point {
            at_unix_ms: at,
            sources: vec![Source::History {
                id: entry.id,
                reason: entry.reason,
                len: entry.len,
            }],
        };
        if entry.reason == Reason::Saved {
            let same = (undo_points.iter().enumerate())
                .filter_map(|(ix, undo)| Some((ix, undo.as_ref()?)))
                .filter(|(_, undo)| matches!(undo.sources[..], [Source::Undo { saved: true, .. }]))
                .map(|(ix, undo)| (ix, undo.at_unix_ms.abs_diff(at)))
                .filter(|&(_, apart)| apart <= SAME_SAVE_MS)
                .min_by_key(|&(_, apart)| apart);
            if let Some((ix, _)) = same
                && let Some(undo) = undo_points[ix].take()
            {
                point.sources.extend(undo.sources);
            }
        }
        points.push(point);
    }
    points.extend(undo_points.into_iter().flatten());
    points.sort_by_key(|point| (point.at_unix_ms, point.sources[0].rank()));
    Timeline { points }
}

/// `time` in milliseconds since the Unix epoch, 0 before it.
fn millis(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// What `point` is, seen at `now` (seconds since the Unix epoch, as
/// [`commit_rows::now`] gives it), as its first source says:
/// `a1b2c3d Fix the parser · Daryl · 3 days ago`, `Saved · 2026-12-08 14:05
/// · 12 KB`, `Changed on disk · …`, or `Change 42 · 2 minutes ago · +12 −3`.
pub(crate) fn label(point: &Point, now: i64) -> String {
    let at = i64::try_from(point.at_unix_ms / 1000).unwrap_or(i64::MAX);
    match &point.sources[0] {
        Source::Commit { commit, .. } => tr!(
            "workbench-navigation-timeline-commit",
            short = commit.short.as_str(),
            summary = commit.summary.as_str(),
            author = commit.author.as_str(),
            ago = commit_rows::ago(now - commit.time)
        ),
        Source::History { reason, len, .. } => tr!(
            "workbench-navigation-timeline-history",
            reason = match reason {
                Reason::Saved => "saved",
                Reason::External => "external",
            },
            stamp = stamp(point.time()),
            size = fe_gpui::size_text(*len)
        ),
        Source::Undo {
            seq,
            inserted,
            removed,
            ..
        } => tr!(
            "workbench-navigation-timeline-change",
            seq = seq.to_string(),
            ago = commit_rows::ago(now - at),
            inserted = *inserted as u64,
            removed = *removed as u64
        ),
    }
    .to_string()
}

/// The day `point` falls on in local time, seen at `now` (seconds since the
/// Unix epoch): `Today`, `Yesterday` or its date, `2026-12-01`.
pub(crate) fn day(point: &Point, now: i64) -> String {
    let date = |time: SystemTime| stamp(time)[..10].to_owned();
    let now = UNIX_EPOCH + Duration::from_secs(u64::try_from(now).unwrap_or(0));
    let today = stamp(now);
    // Back past today's midnight: the wall clock's time of day, and two hours
    // more for a daylight saving change, is yesterday.
    let (hours, minutes) = (
        today[11..13].parse().unwrap_or(0u64),
        today[14..16].parse().unwrap_or(0u64),
    );
    let back = Duration::from_secs((hours + 2) * 3600 + minutes * 60);
    let yesterday = now.checked_sub(back).map(date);
    let day = date(point.time());
    if day == today[..10] {
        tr!("workbench-navigation-timeline-today").to_string()
    } else if Some(&day) == yesterday.as_ref() {
        tr!("workbench-navigation-timeline-yesterday").to_string()
    } else {
        day
    }
}

/// The repository of the file at `path`, none outside one, its git run
/// under `grant`, as `git_history` finds it. Runs on the background
/// executor.
fn find_repo(path: &Path, grant: &Grant) -> Result<Option<(Repo, PathBuf)>, String> {
    let real = git::resolve(path);
    let Some(folder) = real.ancestors().skip(1).find(|folder| folder.is_dir()) else {
        return Ok(None);
    };
    let repo = Repo::discover_with(folder, grant).map_err(|error| error.to_string())?;
    Ok(repo.map(|repo| (repo, real)))
}

impl Workbench {
    /// The timeline of `path`, open in `editor`: its commits and local
    /// history entries read on the background executor, its undo tree on
    /// the main thread now. A file outside a repository, or in a root git
    /// isn't trusted in, has no commits; with no local history store, it
    /// has no entries. A source that fails to read adds no points.
    pub(crate) fn read_timeline(
        &self,
        path: &Path,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Task<Timeline> {
        let tree = (editor.read(cx).model().buffer()).undo_tree(&Origin::User);
        let grant = self.git_trust(cx);
        let history = fe_gpui::pane_item::local_history(cx);
        let path = path.to_owned();
        cx.background_spawn(async move {
            let commits = grant.map_or(Ok(Vec::new()), |grant| {
                let Some((repo, real)) = find_repo(&path, &grant)? else {
                    return Ok(Vec::new());
                };
                (repo.file_log(&real, git_history::LIMIT)).map_err(|error| error.to_string())
            });
            let commits = commits.unwrap_or_else(|error| {
                log::warn!("file timeline: can't read the git log of {path:?}: {error}");
                Vec::new()
            });
            let entries = history.map_or(Ok(Vec::new()), |history| history.entries(&path));
            let entries = entries.unwrap_or_else(|error| {
                log::warn!("file timeline: can't read the local history of {path:?}: {error}");
                Vec::new()
            });
            merge(commits, entries, &tree)
        })
    }

    /// The text of `path` at `point`: its local history entry's, if it has
    /// one, read as the local history browser reads it; else its commit's,
    /// both on the background executor (empty where the commit has no
    /// file); else its undo state's, in `editor`'s buffer, on the main
    /// thread now.
    pub(crate) fn text_of(
        &self,
        point: &Point,
        path: &Path,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Task<TextOf> {
        let ranked = |rank| point.sources.iter().find(|source| source.rank() == rank);
        if let Some(&Source::History { id, .. }) = ranked(1) {
            let Some(history) = fe_gpui::pane_item::local_history(cx) else {
                let message = tr!("workbench-navigation-timeline-no-history");
                return Task::ready(TextOf::Failed(message.to_string()));
            };
            let path = path.to_owned();
            return cx.background_spawn(async move {
                match history.read(&path, id) {
                    Ok(bytes) => {
                        let buffer = Buffer::from_file_contents(&String::from_utf8_lossy(&bytes));
                        TextOf::Ready(buffer.text().to_string())
                    }
                    Err(error) => TextOf::Failed(error.to_string()),
                }
            });
        }
        if let Some(Source::Commit { commit, path: at }) = ranked(0) {
            let Some(grant) = self.git_trust(cx) else {
                return Task::ready(TextOf::Failed(git_untrusted()));
            };
            let (id, at, path) = (commit.id.clone(), at.clone(), path.to_owned());
            return cx.background_spawn(async move {
                let text = find_repo(&path, &grant).and_then(|repo| {
                    let Some((repo, _)) = repo else {
                        return Err(tr!("workbench-git-not-a-repository").to_string());
                    };
                    (repo.text_at(&id, &at)).map_err(|error| error.to_string())
                });
                match text {
                    Ok(text) => TextOf::Ready(text.unwrap_or_default()),
                    Err(error) => TextOf::Failed(error),
                }
            });
        }
        let Some(&Source::Undo { seq, .. }) = ranked(2) else {
            return Task::ready(TextOf::Ready(String::new()));
        };
        Task::ready(undo_text(editor, seq, cx))
    }
}

/// The text of the user's undo state `seq` in `editor`'s buffer.
fn undo_text(editor: &Entity<EditorView>, seq: u64, cx: &App) -> TextOf {
    match (editor.read(cx).model().buffer()).text_at(&Origin::User, seq) {
        Ok(Some(text)) => TextOf::Ready(text.to_string()),
        Ok(None) => {
            let message = tr!(
                "workbench-navigation-timeline-change-gone",
                seq = seq.to_string()
            );
            TextOf::Failed(message.to_string())
        }
        Err(error) => TextOf::Failed(error.to_string()),
    }
}
