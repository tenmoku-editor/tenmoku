//! Each file's added and removed line counts for a commit or a range, from
//! `git diff-tree --numstat`.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::cli::{self, Access};
use crate::commit_log::path_of;
use crate::{GitError, Repo};

/// One changed file's line counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStat {
    pub path: PathBuf,
    /// The old path of a rename.
    pub from: Option<PathBuf>,
    /// Lines added; `None` for a binary file.
    pub added: Option<u32>,
    /// Lines removed; `None` for a binary file.
    pub removed: Option<u32>,
}

/// The files a commit or a range changed, with their line counts, sorted by path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitStats {
    pub files: Vec<FileStat>,
}

impl CommitStats {
    /// Lines added and removed over all files; binary files count as none.
    pub fn total(&self) -> (u32, u32) {
        self.files.iter().fold((0, 0), |(added, removed), file| {
            (
                added.saturating_add(file.added.unwrap_or(0)),
                removed.saturating_add(file.removed.unwrap_or(0)),
            )
        })
    }
}

impl Repo {
    /// The line counts of `commit` (an id or any revision) against its first
    /// parent, or the empty tree for a root commit (a shallow clone's oldest
    /// included), renames detected. Blocks until git exits.
    pub fn commit_stats(&self, commit: &str) -> Result<CommitStats, GitError> {
        let id = self.resolve_commit(commit)?;
        // `rev-list`, unlike the commit object, knows a shallow clone's cuts.
        let args = ["rev-list", "--parents", "--max-count=1", id.as_str()].map(OsString::from);
        let stdout = cli::run(&self.workdir, Access::Read, &args, None)?;
        let ids = String::from_utf8_lossy(&stdout);
        self.stats_between(ids.split_whitespace().nth(1), &id)
    }

    /// The line counts between commits `from` and `to`, as
    /// [`Repo::range_files`] compares them.
    pub fn range_stats(&self, from: &str, to: &str) -> Result<CommitStats, GitError> {
        let from = self.resolve_commit(from)?;
        let to = self.resolve_commit(to)?;
        self.stats_between(Some(&from), &to)
    }

    /// [`Repo::range_stats`] of full ids; `from` `None` is the empty tree.
    fn stats_between(&self, from: Option<&str>, to: &str) -> Result<CommitStats, GitError> {
        let mut args: Vec<OsString> = [
            "diff-tree",
            "-r",
            "-z",
            "-M",
            "--numstat",
            "--no-relative",
            "--no-commit-id",
        ]
        .map(OsString::from)
        .into();
        args.push(from.unwrap_or("--root").into());
        args.push(to.into());
        let stdout = cli::run(&self.workdir, Access::Read, &args, None)?;

        let mut files = Vec::new();
        let mut tokens = stdout.split(|&byte| byte == 0);
        while let Some(record) = tokens.next() {
            if record.is_empty() {
                continue;
            }
            let mut fields = record.splitn(3, |&byte| byte == b'\t');
            let (Some(added), Some(removed), Some(path)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            // A rename has an empty path here, then the old and new paths.
            let (from, path) = if path.is_empty() {
                let (Some(from), Some(to)) = (tokens.next(), tokens.next()) else {
                    break;
                };
                (Some(path_of(from)), path_of(to))
            } else {
                (None, path_of(path))
            };
            files.push(FileStat {
                path: self.workdir.join(path),
                from: from.map(|from| self.workdir.join(from)),
                added: count(added),
                removed: count(removed),
            });
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(CommitStats { files })
    }
}

/// A numstat count; `-` (binary) is `None`.
fn count(field: &[u8]) -> Option<u32> {
    std::str::from_utf8(field).ok()?.parse().ok()
}
