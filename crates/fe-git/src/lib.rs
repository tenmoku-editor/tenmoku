//! Git status and HEAD contents for a project, through gix (gitoxide); writes
//! go through the `git` executable.
//!
//! [`Repo`] answers the two questions the Changes panel and the editor's
//! changed-row highlighting ask of a repository: which files differ from HEAD
//! ([`Repo::status`]) and what a file's text is at HEAD ([`Repo::head_text`]);
//! which commit last changed each row of a file ([`Repo::blame`]); and which
//! commits changed a file, following renames ([`Repo::file_log`], through the `git` CLI);
//! a branch's or every branch's commits with parents and ref names ([`Repo::log`]) and the
//! files a commit changed ([`Repo::commit_files`]) with their line counts ([`Repo::commit_stats`]), with [`graph`] laying out their lanes;
//! and the files it tracks or would add ([`Repo::listed_files`]).
//! A pull request is fetched into private refs without checking it out
//! ([`Repo::fetch_pull_request`]), and read from its [`Repo::merge_base`] with
//! [`Repo::range_files`] and [`Repo::range_stats`].
//! An agent lane's linked worktree is added, listed and removed here
//! ([`Repo::add_worktree_detached`], [`Repo::worktrees`], [`Repo::remove_worktree`]),
//! and its whole state frozen as a commit on a private ref through a temporary
//! index ([`Repo::freeze`], under a [`RefNamespace`]).
//! Every path in and out is absolute. `Repo` is `Send + Sync`, so the workbench
//! can run it on a background thread. Reads use gix. Writes ([`Repo::stage`],
//! [`Repo::unstage`], [`Repo::discard`], [`Repo::set_index_text`], [`Repo::commit`], [`Repo::switch`], [`Repo::create_branch`], [`Repo::create_branch_at`], [`Repo::rename_branch`], [`Repo::delete_branch`], [`Repo::merge_into_current`], [`Repo::stash_push`], [`Repo::stash_pop`], [`Repo::stash_apply`]) and
//! remotes ([`Repo::fetch`], [`Repo::pull`], [`Repo::push`], [`Repo::publish`]) run `git`,
//! asking for credentials only through an [`Askpass`] ([`Repo::set_askpass`]),
//! because gix doesn't apply clean filters or autocrlf when staging; they block,
//! so callers run them off the UI thread.

pub mod askpass;
mod blame;
mod branch;
mod cli;
mod commit;
mod commit_log;
mod commit_stats;
pub mod conflict_markers;
mod files;
pub mod graph;
mod index;
pub mod l10n;
mod log;
mod refs;
mod remote;
pub mod remote_link;
mod stage;
mod stash;
/// Test support: the `git` runner fe-git's and the workbench's tests build
/// repositories with. Hidden rather than behind a feature, so a test in either
/// crate reaches it with no manifest change.
#[doc(hidden)]
pub mod testing {
    use std::path::Path;
    use std::process::Command;

    /// Runs `git args` in `dir`, with the developer's own config shut out, a
    /// fixed identity and default branch, nothing signed, and both the author
    /// and committer dates at `date`; its output, trimmed. A `-c key=value`
    /// leading `args` overrides these settings. Panics if `git` fails.
    pub fn git_at(dir: &Path, args: &[&str], date: &str) -> String {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(["-c", "init.defaultBranch=main"])
            .args(["-c", "advice.nestedTag=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }
}
mod worktree;

pub use askpass::{Askpass, AskpassRequest};
pub use blame::{BlameRun, CommitInfo};
pub use branch::{BranchError, BranchRef, MergeError, SwitchError};
pub use commit::CommitError;
pub use commit_log::{CommitFile, LogCommit, LogFilter, LogScope, RefKind, RefLabel};
pub use commit_stats::{CommitStats, FileStat};
pub use index::SplitStatus;
pub use log::FileCommit;
pub use refs::Upstream;
pub use refs::{Branch, Head, Tag};
pub use remote::{PullMode, PullRefs, RemoteError};
pub use stash::{StashEntry, StashError};
pub use worktree::{EntryMode, RefNamespace, Revision, TreeEntry, Worktree};

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gix::bstr::{BString, ByteSlice};
use gix::status::index_worktree::Item as WorktreeItem;
use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};

/// How far into a blob git looks for a NUL byte to decide it's binary.
const BINARY_PROBE_LEN: usize = 8000;

/// A failure reading the repository. gix's errors are kept as text.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("{}", kiln_l10n::tr!("git-error", message = .0.as_str()))]
    Gix(String),
    /// No `git` executable on `PATH`.
    #[error("{}", kiln_l10n::tr!("git-missing"))]
    GitMissing,
    /// `git` ran and exited non-zero (`code` is `None` when a signal killed it).
    #[error("{}", kiln_l10n::tr!("git-command-failed", args = args.join(" "), code = format!("{code:?}"), stderr = stderr.as_str()))]
    Command {
        args: Vec<String>,
        code: Option<i32>,
        stderr: String,
    },
    /// A path that isn't inside the working tree.
    #[error("{}", kiln_l10n::tr!("git-outside-worktree", path = .0.display().to_string()))]
    OutsideWorktree(PathBuf),
    #[error("{}", kiln_l10n::tr!("git-error", message = .0.as_str()))]
    Io(String),
    /// The [`Grant`] the repository was opened under was revoked: nothing
    /// ran.
    #[error("{}", kiln_l10n::tr!("git-revoked"))]
    Revoked,
}

impl GitError {
    fn from_gix(err: impl std::fmt::Display) -> Self {
        GitError::Gix(err.to_string())
    }
}

/// How a file differs from HEAD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// In HEAD and in the working tree, with different content or mode (a type
    /// change included).
    Modified,
    /// In the index but not in HEAD.
    Added,
    /// In HEAD, but missing from the working tree or removed from the index.
    Deleted,
    /// In neither the index nor HEAD, and not ignored.
    Untracked,
    /// An unmerged index entry.
    Conflicted,
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// Absolute path of the file.
    pub path: PathBuf,
    pub kind: ChangeKind,
}

/// Leave to run git in a repository, until revoked: a repository's own
/// config names programs git runs (filter drivers, an fsmonitor, an ssh
/// command), so its owner decides whether it may. A [`Repo`] opened with one
/// ([`Repo::discover_with`]) checks it just before each git it runs, the
/// `git` executable or a gix status read (which runs filter drivers), so
/// work holding the repository runs nothing once it's revoked, whatever
/// thread it's on. Clones share it; a revoked grant never comes back.
#[derive(Clone, Debug)]
pub struct Grant(Arc<AtomicBool>);

impl Grant {
    /// A grant in force.
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }

    /// Revokes it, for every clone and every repository opened with it.
    pub fn revoke(&self) {
        self.0.store(false, Ordering::SeqCst);
    }

    /// Whether it's still in force.
    pub fn is_live(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// [`GitError::Revoked`] once it's revoked.
    pub fn check(&self) -> Result<(), GitError> {
        match self.is_live() {
            true => Ok(()),
            false => Err(GitError::Revoked),
        }
    }
}

impl Default for Grant {
    fn default() -> Self {
        Self::new()
    }
}

/// A repository's working tree, and the grant git runs there under, if it
/// was opened with one: what every git run is given, so it checks the grant
/// just before it starts.
#[derive(Clone, Debug)]
pub(crate) struct Workdir {
    path: PathBuf,
    grant: Option<Grant>,
}

impl Workdir {
    /// [`GitError::Revoked`] if git may no longer run here.
    pub(crate) fn check(&self) -> Result<(), GitError> {
        self.grant.as_ref().map_or(Ok(()), Grant::check)
    }

    pub(crate) fn into_os_string(self) -> OsString {
        self.path.into_os_string()
    }
}

impl Deref for Workdir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Workdir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// A repository with a working tree.
pub struct Repo {
    repo: gix::ThreadSafeRepository,
    workdir: Workdir,
    /// How remote commands ask for credentials; never, without one.
    askpass: Option<Askpass>,
}

impl Repo {
    /// The repository containing `path`, searching upward, whose git runs
    /// only while `grant` is in force ([`Grant`]): [`GitError::Revoked`] if
    /// it isn't now. `None` outside any repository, and for a bare one.
    pub fn discover_with(path: &Path, grant: &Grant) -> Result<Option<Repo>, GitError> {
        grant.check()?;
        let Some(mut repo) = Self::discover(path)? else {
            return Ok(None);
        };
        repo.workdir.grant = Some(grant.clone());
        Ok(Some(repo))
    }

    /// The repository containing `path`, searching upward, with no grant:
    /// git runs there whoever's folder it is. For tests and for repositories
    /// the app made itself; a folder the user opened goes through
    /// [`Repo::discover_with`]. `None` outside any repository, and for a
    /// bare one.
    pub fn discover(path: &Path) -> Result<Option<Repo>, GitError> {
        use gix::discover::upwards::Error as Upwards;
        let repo = match gix::ThreadSafeRepository::discover(path) {
            Ok(repo) => repo,
            Err(err) => {
                return match err.downcast_any_ref::<Upwards>() {
                    Some(
                        Upwards::NoGitRepository { .. }
                        | Upwards::NoGitRepositoryWithinCeiling { .. }
                        | Upwards::NoGitRepositoryWithinFs { .. },
                    ) => Ok(None),
                    _ => Err(GitError::from_gix(err)),
                };
            }
        };
        let Some(workdir) = repo.work_dir() else {
            return Ok(None);
        };
        let workdir = std::path::absolute(workdir).map_err(GitError::from_gix)?;
        Ok(Some(Repo {
            repo,
            workdir: Workdir {
                path: workdir,
                grant: None,
            },
            askpass: None,
        }))
    }

    /// [`GitError::Revoked`] if the grant it was opened with
    /// ([`Repo::discover_with`]) was revoked: what a caller running git here
    /// itself checks just before it does.
    pub fn check_grant(&self) -> Result<(), GitError> {
        self.workdir.check()
    }

    /// The root of the working tree.
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// Every file whose working-tree content differs from HEAD, staged and
    /// unstaged changes combined, sorted by path. Renames aren't tracked and
    /// submodules are skipped. The index's refreshed stat cache isn't written
    /// back.
    pub fn status(&self) -> Result<Vec<FileStatus>, GitError> {
        // It may run the repository's filter drivers.
        self.workdir.check()?;
        let repo = self.repo.to_thread_local();
        let iter = repo
            .status(gix::progress::Discard)
            .map_err(GitError::from_gix)?
            .untracked_files(gix::status::UntrackedFiles::Files)
            // Status of the whole repository, not just the process's current directory.
            .dirwalk_options(|options| options.empty_patterns_match_prefix(false))
            .index_worktree_submodules(None)
            .index_worktree_rewrites(None)
            .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
            .into_iter(Vec::<BString>::new())
            .map_err(GitError::from_gix)?;

        let mut paths: BTreeMap<BString, Flags> = BTreeMap::new();
        for item in iter {
            match item.map_err(GitError::from_gix)? {
                gix::status::Item::TreeIndex(change) => {
                    use gix::diff::index::ChangeRef;
                    if change.entry_mode().is_submodule() {
                        continue;
                    }
                    let flags = paths.entry(change.location().to_owned()).or_default();
                    match change {
                        ChangeRef::Addition { .. } => flags.staged_add = true,
                        ChangeRef::Deletion { .. } => flags.staged_delete = true,
                        ChangeRef::Modification { .. } | ChangeRef::Rewrite { .. } => {
                            flags.modified = true
                        }
                    }
                }
                gix::status::Item::IndexWorktree(item) => match item {
                    WorktreeItem::Modification {
                        entry,
                        rela_path,
                        status,
                        ..
                    } => {
                        if entry.mode.is_submodule() {
                            continue;
                        }
                        let flags = match status {
                            EntryStatus::Conflict { .. } => Flags {
                                conflicted: true,
                                ..Flags::default()
                            },
                            EntryStatus::Change(Change::Removed) => Flags {
                                removed: true,
                                ..Flags::default()
                            },
                            EntryStatus::Change(Change::Type { .. }) => Flags {
                                modified: true,
                                ..Flags::default()
                            },
                            EntryStatus::Change(Change::Modification {
                                executable_bit_changed,
                                content_change,
                                ..
                            }) => Flags {
                                modified: executable_bit_changed || content_change.is_some(),
                                ..Flags::default()
                            },
                            EntryStatus::IntentToAdd => Flags {
                                staged_add: true,
                                ..Flags::default()
                            },
                            EntryStatus::Change(Change::SubmoduleModification(_))
                            | EntryStatus::NeedsUpdate(_) => continue,
                        };
                        paths.entry(rela_path).or_default().merge(flags);
                    }
                    WorktreeItem::DirectoryContents { entry, .. } => {
                        let is_file = matches!(
                            entry.disk_kind,
                            Some(gix::dir::entry::Kind::File | gix::dir::entry::Kind::Symlink)
                        );
                        if is_file && entry.status == gix::dir::entry::Status::Untracked {
                            paths.entry(entry.rela_path).or_default().untracked = true;
                        }
                    }
                    // Rename tracking is off, so there are no rewrites.
                    WorktreeItem::Rewrite { .. } => {}
                },
            }
        }

        Ok(paths
            .into_iter()
            .filter_map(|(rela_path, flags)| {
                let kind = flags.kind()?;
                let path = self
                    .workdir
                    .join(gix::path::from_bstr(rela_path.as_bstr()).ok()?);
                Some(FileStatus { path, kind })
            })
            .collect())
    }

    /// The text of `path`'s blob in HEAD's tree, decoded as UTF-8 (lossily).
    /// `None` when HEAD is unborn, `path` isn't in HEAD's tree or is outside the
    /// working tree, or the blob is binary.
    pub fn head_text(&self, path: &Path) -> Result<Option<String>, GitError> {
        let Some(rela_path) = self.rela_path(path) else {
            return Ok(None);
        };
        let repo = self.repo.to_thread_local();
        let mut head = repo.head().map_err(GitError::from_gix)?;
        if head.is_unborn() {
            return Ok(None);
        }
        let commit = head.peel_to_commit().map_err(GitError::from_gix)?;
        commit_text(&commit, rela_path)
    }

    /// The size in bytes of `path`'s blob in HEAD's tree, read from the
    /// object's header without loading it, so a caller can refuse one too
    /// large before [`Repo::head_text`] reads it whole. `None` where
    /// `head_text` finds no blob.
    pub fn head_blob_size(&self, path: &Path) -> Result<Option<u64>, GitError> {
        let Some(rela_path) = self.rela_path(path) else {
            return Ok(None);
        };
        let repo = self.repo.to_thread_local();
        let mut head = repo.head().map_err(GitError::from_gix)?;
        if head.is_unborn() {
            return Ok(None);
        }
        let commit = head.peel_to_commit().map_err(GitError::from_gix)?;
        let tree = commit.tree().map_err(GitError::from_gix)?;
        let Some(entry) = tree
            .lookup_entry_by_path(rela_path)
            .map_err(GitError::from_gix)?
        else {
            return Ok(None);
        };
        if !entry.mode().is_blob_or_symlink() {
            return Ok(None);
        }
        let header = repo
            .find_header(entry.object_id())
            .map_err(GitError::from_gix)?;
        Ok(Some(header.size()))
    }

    /// `path` relative to the working tree, `None` outside it or for the
    /// working tree itself.
    fn rela_path<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        let rela_path = path.strip_prefix(&self.workdir).ok()?;
        (!rela_path.as_os_str().is_empty()).then_some(rela_path)
    }

    /// HEAD's commit id in hex, `None` when HEAD is unborn (or can't be read),
    /// so callers can tell when HEAD moved.
    pub fn head_id(&self) -> Option<String> {
        let repo = self.repo.to_thread_local();
        let mut head = repo.head().ok()?;
        if head.is_unborn() {
            return None;
        }
        head.peel_to_commit()
            .ok()
            .map(|commit| commit.id.to_string())
    }
}

/// `rela_path`'s blob in `commit`'s tree, `None` when the tree has no blob or
/// symlink there.
fn commit_blob<'repo>(
    commit: &gix::Commit<'repo>,
    rela_path: &Path,
) -> Result<Option<gix::Object<'repo>>, GitError> {
    let tree = commit.tree().map_err(GitError::from_gix)?;
    let Some(entry) = tree
        .lookup_entry_by_path(rela_path)
        .map_err(GitError::from_gix)?
    else {
        return Ok(None);
    };
    if !entry.mode().is_blob_or_symlink() {
        return Ok(None);
    }
    entry.object().map(Some).map_err(GitError::from_gix)
}

/// The text of `rela_path`'s blob in `commit`'s tree, decoded as UTF-8
/// (lossily) with one leading BOM dropped, as the buffer drops it on load;
/// `None` when it isn't there or is binary. A UTF-16 blob isn't valid UTF-8,
/// so its text is still garbage (the buffer decodes UTF-16, the base doesn't).
fn commit_text(commit: &gix::Commit<'_>, rela_path: &Path) -> Result<Option<String>, GitError> {
    let Some(object) = commit_blob(commit, rela_path)? else {
        return Ok(None);
    };
    if is_binary(&object.data) {
        return Ok(None);
    }
    Ok(Some(blob_text(&object.data)))
}

/// `data` as lossy UTF-8, minus one leading UTF-8 BOM.
pub(crate) fn blob_text(data: &[u8]) -> String {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    String::from_utf8_lossy(data).into_owned()
}

/// Whether git would take `data` for binary: a NUL in its first 8000 bytes.
fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(BINARY_PROBE_LEN)].contains(&0)
}

/// What the status passes found for one path.
#[derive(Debug, Default, Clone, Copy)]
struct Flags {
    /// In the index, not in HEAD (or marked intent-to-add).
    staged_add: bool,
    /// In HEAD, not in the index.
    staged_delete: bool,
    /// In the index, missing from the working tree.
    removed: bool,
    /// Content or mode differs between HEAD and the index, or the index and the working tree.
    modified: bool,
    /// On disk, in neither the index nor HEAD, not ignored.
    untracked: bool,
    /// An unmerged index entry.
    conflicted: bool,
}

impl Flags {
    fn merge(&mut self, other: Flags) {
        self.staged_add |= other.staged_add;
        self.staged_delete |= other.staged_delete;
        self.removed |= other.removed;
        self.modified |= other.modified;
        self.untracked |= other.untracked;
        self.conflicted |= other.conflicted;
    }

    /// The combined kind, or `None` when the working tree matches HEAD after all
    /// (a file staged as new and then deleted from disk).
    fn kind(self) -> Option<ChangeKind> {
        if self.conflicted {
            Some(ChangeKind::Conflicted)
        } else if self.staged_add {
            (!self.removed).then_some(ChangeKind::Added)
        } else if self.staged_delete || self.removed {
            Some(ChangeKind::Deleted)
        } else if self.modified {
            Some(ChangeKind::Modified)
        } else if self.untracked {
            Some(ChangeKind::Untracked)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Repo>();
    }

    /// Runs `git` in `dir`, the developer's own config shut out.
    #[cfg(unix)]
    fn git(dir: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(["-c", "init.defaultBranch=main", "-c", "user.name=t"])
            .args(["-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("run git");
        assert!(output.status.success(), "git {args:?} failed");
    }

    /// A repository at `root` whose files all have filter `x`, whose clean
    /// command touches `marker`, and `a.txt` rewritten with its same bytes
    /// and a later modified time, so a status read or `git add` runs it.
    #[cfg(unix)]
    fn trapped(root: &Path, marker: &Path) {
        git(root, &["init", "-q"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        std::fs::write(root.join(".gitattributes"), "* filter=x\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "a"]);
        let clean = format!("sh -c 'touch {}; cat'", marker.display());
        git(root, &["config", "filter.x.clean", &clean]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let file = std::fs::File::options()
            .write(true)
            .open(root.join("a.txt"));
        file.unwrap().set_modified(later).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_revoked_grant_opens_nothing_and_runs_no_git() {
        let dir = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(dir.path()).unwrap();
        let (root, marker) = (base.join("work"), base.join("ran"));
        std::fs::create_dir(&root).unwrap();
        trapped(&root, &marker);

        // Revoked before it's opened: not opened.
        let revoked = Grant::new();
        revoked.revoke();
        let opened = Repo::discover_with(&root, &revoked);
        assert!(
            matches!(opened, Err(GitError::Revoked)),
            "{:?}",
            opened.err()
        );

        // Opened while in force, then revoked: neither the status read nor
        // the git executable runs, and each says why.
        let grant = Grant::new();
        let repo = Repo::discover_with(&root, &grant)
            .unwrap()
            .expect("a repository");
        let held = grant.clone();
        held.revoke();
        assert!(!grant.is_live(), "clones share it");
        assert!(matches!(repo.status(), Err(GitError::Revoked)));
        assert!(matches!(repo.status_split(), Err(GitError::Revoked)));
        let staged = repo.stage(&[root.join("a.txt")]);
        assert!(matches!(staged, Err(GitError::Revoked)), "{staged:?}");
        assert!(matches!(repo.check_grant(), Err(GitError::Revoked)));
        assert!(repo.commit_web_url("HEAD").is_none());
        assert!(!marker.exists(), "the folder's filter never ran");

        // In force, the same reads run it, as git would.
        let live = Grant::new();
        let repo = Repo::discover_with(&root, &live)
            .unwrap()
            .expect("a repository");
        repo.status_split().unwrap();
        assert!(marker.exists(), "the status read ran the filter");
    }

    #[cfg(unix)]
    #[test]
    fn a_grant_revoked_between_two_git_runs_stops_the_second() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        git(&root, &["init", "-q"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        let grant = Grant::new();
        let repo = Repo::discover_with(&root, &grant)
            .unwrap()
            .expect("a repository");
        repo.stage(&[root.join("a.txt")]).unwrap();
        std::fs::write(root.join("b.txt"), "two\n").unwrap();
        grant.revoke();
        let staged = repo.stage(&[root.join("b.txt")]);
        assert!(matches!(staged, Err(GitError::Revoked)), "{staged:?}");
        let listed = std::process::Command::new("git")
            .args(["ls-files"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&listed.stdout), "a.txt\n");
    }
}
