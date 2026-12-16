//! The machine a window's files live on (docs/decisions/j8wvgszah0-remote-development.md
//! § 5): one trait per kind of access, held together in a [`HostSet`], each
//! with a local impl that is the code the editor ran before there was a
//! seam, moved rather than rewritten.
//!
//! So far there is [`FsHost`], whose local impl is [`LocalFs`], less the
//! project tree's operations ([`FsHost::list_tree`] and those after it):
//! their local impl is fe-project's, which this crate can't depend on
//! (docs/decisions/5zajsn5anw-fs-host-tree.md). [`WatchHost`] and
//! [`SearchHost`] hand back a [`Subscription`] and [`Stream`]s, and their
//! local impls are fe-project's too
//! (docs/decisions/7p724bm90r-watch-search-host.md). [`PtyHost`] runs a
//! terminal's shell, and its local impl is fe-terminal's. A window's
//! [`ProjectLocation`] says which machine its hosts are for, and has the
//! text form recents and the command line write it in. [`ProcessHost`]
//! runs programs, [`LocalProcess`] as kiln-core's `ProcessTree`s. The other
//! traits (git) join them here.
//!
//! This crate is GPUI-free and depends on none of the fe-* crates that use
//! it (fe-project, fe-buffer, fe-editor, fe-terminal, fe-git, fe-workbench),
//! and it holds no UI text: errors it can't name with an
//! [`io::ErrorKind`] carry a [`PathError`] that the caller words.

mod local;
mod location;
mod process;
mod pty;
mod search;
mod stream;
mod tree;
mod watch;

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::Metadata,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

pub use local::{CommitOptions, LocalFs};
pub use location::{
    HostId, HostKind, LocationError, ProjectLocation, RemotePath, RemoteUnsupported, SSH_SCHEME,
};
pub use process::{
    ErrPipe, LocalProcess, LoginShell, Pipe, ProcSpec, ProcStdio, ProcessExit, ProcessHost,
    ProcessIo, ProcessKill,
};
#[cfg(unix)]
pub use pty::{LinkNotice, LinkWatch, PtyControl, PtyStream};
pub use pty::{PtyEnds, PtyHost, PtyIo, PtySize};
pub use search::{
    FileMatches, FilesStream, FilesSummary, LineMatch, SearchFailed, SearchFilter, SearchHost,
    SearchOptions, SearchQuery, SearchStream, SearchSummary,
};
pub use stream::{Ended, Stream, StreamSender, Subscription};
pub use tree::{
    Created, Entry, EntryId, EntryKind, Excludes, ListReply, ListRequest, ListingLost, Placed,
    RequestError, TrashRecord,
};
pub use watch::{FsChange, WatchHost};

/// What a file on disk looked like when it was read or saved: compared
/// before a save to tell whether something else wrote it since. A client
/// treats a remote host's stamps as opaque, comparing them only for
/// equality.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    pub len: u64,
    pub modified: SystemTime,
    #[cfg(unix)]
    pub dev: u64,
    #[cfg(unix)]
    pub ino: u64,
}

impl DiskStamp {
    pub fn from_metadata(metadata: &Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified()?,
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
        })
    }

    /// The stamp of the file at `path`, following symlinks; `None` when
    /// there's no file there.
    pub fn of(path: impl AsRef<Path>) -> io::Result<Option<Self>> {
        match std::fs::metadata(path) {
            Ok(metadata) => Self::from_metadata(&metadata).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// What a write expects to replace (D § 7, "Write preconditions").
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WriteExpect {
    /// Overwrite was chosen: replace whatever is there.
    Overwrite,
    /// The writer doesn't know the file's state. What the host finds when
    /// the write starts must still be there at the commit, and a path
    /// found empty is committed without clobbering.
    AsFound,
    /// No file may be at the path: a new file, or a Save As destination.
    /// A symlink at the path when the write starts is followed, and the
    /// file it names must be missing; anything that appears at the path,
    /// or at that file, before the commit is a conflict. (D § 7 has
    /// "not even a symlink"; the local impl keeps today's save through a
    /// dangling link, and a Save As refuses one with
    /// [`CommitOptions::at_the_path`]: docs/decisions/h6ngbbm2jd-fe-host.md.)
    Absent,
    /// The file must still be the one with this stamp: one deleted since is
    /// a conflict too, unless the local commit is told otherwise
    /// ([`CommitOptions::deleted_is_written`], as an editor's save of a
    /// deleted file is: docs/decisions/h6ngbbm2jd-fe-host.md).
    Matches(DiskStamp),
}

/// A write refused because the file isn't what [`WriteExpect`] said.
/// Nothing was written.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The file at the path as the host found it on refusing, following
    /// symlinks; `None` when there's none (a symlink to nothing, say).
    pub current: Option<DiskStamp>,
}

/// Why [`FsHost::write_atomic`] didn't write.
#[derive(Debug)]
pub enum WriteError {
    Conflict(Conflict),
    Io(io::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Conflict(_) => f.write_str("the file changed since it was read"),
            WriteError::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WriteError::Conflict(_) => None,
            WriteError::Io(error) => Some(error),
        }
    }
}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> Self {
        WriteError::Io(error)
    }
}

/// A path the host can't write, for a reason with no [`io::ErrorKind`] of
/// its own: the inner error of the [`io::Error`] it fails with, for the
/// caller to word ([`PathError::of`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PathError {
    /// A directory, where the platform has no `EISDIR` to say so.
    IsADirectory,
    /// Something that is neither a file nor a directory: a FIFO, a socket,
    /// a device.
    NotARegularFile,
    /// More symlinks than a lookup follows.
    SymlinkLoop,
}

impl PathError {
    /// The [`PathError`] `error` carries, if it does.
    pub fn of(error: &io::Error) -> Option<PathError> {
        error.get_ref()?.downcast_ref().copied()
    }

    pub(crate) fn into_io(self) -> io::Error {
        let kind = match self {
            PathError::IsADirectory => io::ErrorKind::IsADirectory,
            PathError::NotARegularFile => io::ErrorKind::InvalidInput,
            PathError::SymlinkLoop => io::ErrorKind::Other,
        };
        io::Error::new(kind, self)
    }
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PathError::IsADirectory => "is a directory",
            PathError::NotARegularFile => "not a regular file",
            PathError::SymlinkLoop => "too many levels of symbolic links",
        })
    }
}

impl std::error::Error for PathError {}

/// What is at a path.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FileKind {
    File,
    Dir,
    Symlink,
    /// A FIFO, socket, device and the like.
    Other,
}

impl FileKind {
    pub fn of(file_type: std::fs::FileType) -> Self {
        if file_type.is_symlink() {
            FileKind::Symlink
        } else if file_type.is_file() {
            FileKind::File
        } else if file_type.is_dir() {
            FileKind::Dir
        } else {
            FileKind::Other
        }
    }
}

/// What [`FsHost::stat`] found at a path, symlinks followed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub kind: FileKind,
    pub stamp: DiskStamp,
}

/// One entry of [`FsHost::list_dir`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: OsString,
    /// The entry itself, a symlink not followed.
    pub kind: FileKind,
}

/// The project folder a project-wide replace works beneath (fe-workbench's
/// `search_replace`): the path it was given, that path resolved, and the
/// folder's device and inode (on Windows, its volume's serial number and
/// file index), as they were when [`FsHost::beneath`] took them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Beneath {
    pub root: PathBuf,
    pub resolved: PathBuf,
    pub id: (u64, u64),
}

/// Why a file beneath a [`Beneath`] folder was left as it was, for the
/// caller to word.
#[derive(Debug)]
pub enum BeneathRefused {
    /// The path isn't a file's beneath the folder.
    Outside,
    /// The folder isn't the one taken: it, or a folder above it, was moved
    /// or swapped.
    Moved,
    /// Nothing is at the path.
    Gone,
    /// A folder on the way is a symlink, or isn't a folder, or the folder
    /// the file is in was swapped during the write.
    LeftProject,
    /// What's at the path isn't a regular file.
    NotRegular,
    /// The file isn't the one read.
    Changed,
    /// It couldn't be read.
    Unreadable(io::Error),
    /// It couldn't be written.
    NotSaved(io::Error),
    /// The host has no such operation.
    Unsupported,
}

/// How [`FsHost::open_read`] finds the file it opens: as each reader of a
/// search's matches found it before there was a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenRead {
    /// The path, symlinks followed.
    Follow,
    /// The regular file at the path itself, not one a symlink there leads
    /// to; refused if it isn't a regular file.
    NoFollow,
    /// The regular file at the path, a search's of this root (absolute
    /// under it as given, or the root itself), reached from the root
    /// resolved without following a symlink; refused if it isn't a regular
    /// file.
    Beneath(PathBuf),
}

/// A file open for reads at offsets, from [`FsHost::open_read`]: each read
/// is of the one file opened, whatever is at its path since.
pub trait ReadAt: Send {
    /// Reads into `buf` from byte `offset`: how many bytes were read, 0 at
    /// the end.
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize>;
}

/// A host's files. Every call blocks, so run it off the UI thread.
pub trait FsHost: Send + Sync {
    /// The file at `path` and its stamp, taken from the open file before
    /// reading.
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)>;

    /// Replaces the file at `path` with `bytes`, atomically, if it is what
    /// `expect` says; else a [`WriteError::Conflict`], writing nothing.
    /// Returns the new file's stamp. A symlink at `path` is kept, and the
    /// file it names is written.
    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError>;

    /// What is at `path`, symlinks followed; `None` when nothing is.
    fn stat(&self, path: &Path) -> io::Result<Option<Stat>>;

    /// The file at `path`, found as `how` says, open to read parts of: a
    /// search's matching lines, read again. A host that has no such call
    /// fails with `Unsupported`, as [`LocalFs`] does; its local impl is
    /// the workbench's, which opened them so before.
    fn open_read(&self, path: &Path, how: &OpenRead) -> io::Result<Box<dyn ReadAt>> {
        let _ = (path, how);
        Err(tree::unsupported())
    }

    /// Whether names in `root`, a canonical directory, match regardless of
    /// case, as the host's own file system says. `None` when the host can't
    /// say, as here: the caller then probes it.
    fn ignores_case(&self, root: &Path) -> Option<bool> {
        let _ = root;
        None
    }

    /// The entries of the directory at `path`, in no order.
    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>>;

    /// `path` absolute, with its symlinks, `.` and `..` resolved.
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf>;

    /// The target of the symlink at `path`, as the link has it, resolved no
    /// further; an error if `path` isn't a symlink. A host that has no such
    /// call fails with `Unsupported`.
    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        let _ = path;
        Err(tree::unsupported())
    }

    // The project tree's operations, and its undo's, as fe-project's
    // `listing` and `fs_ops` make them (their docs have the rules). Every
    // path is absolute under `root` or relative to it, is reached from the
    // root without following a symlink, and is refused with
    // `InvalidInput` should it leave the root. A host that has none of them
    // fails each with `Unsupported`, as [`LocalFs`] does: their local impl
    // is fe-project's `LocalTreeFs`. Each is confirmed by the host before
    // it returns; nothing is assumed done (D § 11).

    /// Reads one directory of the tree, with the ignore rules of it and of
    /// every directory above it, checking the root and each directory down
    /// to it against the ids `request` has (fe-project `Listing::run`). A
    /// request [`ListRequest::check`] refuses fails so, reading nothing.
    fn list_tree(&self, request: &ListRequest) -> ListReply {
        let _ = request;
        ListReply {
            result: Err(tree::unsupported()),
            id: None,
            lost: None,
        }
    }

    /// Creates file `name` in folder `dir`, holding `contents`, with any
    /// folders `name` names above it; with `folder`, or a `name` ending in
    /// `/`, a folder. Says what it made, for undo (fe-project
    /// `fs_ops::create_recorded_with`).
    fn create_recorded(
        &self,
        root: &Path,
        dir: &Path,
        name: &str,
        contents: &[u8],
        folder: bool,
    ) -> io::Result<Created> {
        let _ = (root, dir, name, contents, folder);
        Err(tree::unsupported())
    }

    /// Renames the entry at `from` to `new_name`, a single component, in
    /// the same folder, never replacing anything; returns its new path
    /// (fe-project `fs_ops::rename`).
    fn rename(&self, root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
        let _ = (root, from, new_name);
        Err(tree::unsupported())
    }

    /// Copies the entry at `path` beside itself under its first free copy
    /// name, saying what the copy is (fe-project
    /// `fs_ops::duplicate_recorded`).
    fn duplicate_recorded(&self, root: &Path, path: &Path) -> io::Result<Placed> {
        let _ = (root, path);
        Err(tree::unsupported())
    }

    /// Copies the entry at `path` into folder `dir` under its own name or
    /// its first free copy name, saying what the copy is (fe-project
    /// `fs_ops::copy_into_recorded`).
    fn copy_into_recorded(&self, root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
        let _ = (root, path, dir);
        Err(tree::unsupported())
    }

    /// The name a paste of the entry at `path` into folder `dir` would take
    /// there now, passing over the names in `planned` (fe-project
    /// `fs_ops::paste_name_besides`, or `fs_ops::paste_name` with none).
    fn paste_name(
        &self,
        root: &Path,
        path: &Path,
        dir: &Path,
        planned: &[OsString],
    ) -> io::Result<OsString> {
        let _ = (root, path, dir, planned);
        Err(tree::unsupported())
    }

    /// Moves the entry at `from` into folder `dir`, named `name` there,
    /// never replacing anything; returns its new path (fe-project
    /// `fs_ops::move_into`).
    fn move_into(&self, root: &Path, from: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
        let _ = (root, from, dir, name);
        Err(tree::unsupported())
    }

    /// Moves the entries at `paths` to the host's Trash, one record for each
    /// entry moved, in the order of their paths (fe-project
    /// `fs_ops::trash_recorded`).
    fn trash_recorded(&self, root: &Path, paths: &[PathBuf]) -> io::Result<Vec<TrashRecord>> {
        let _ = (root, paths);
        Err(tree::unsupported())
    }

    /// Whether what [`FsHost::trash_recorded`] moves can be put back with
    /// [`FsHost::restore`] (fe-project `fs_ops::restores_from_trash`).
    fn restores_from_trash(&self) -> bool {
        false
    }

    /// Puts the entry `trashed` records back where it was, if it is still
    /// the entry its [`EntryId`] says, never replacing anything; returns its
    /// path. `trashed` follows the entry, on failure too (fe-project
    /// `fs_ops::restore`).
    fn restore(&self, root: &Path, trashed: &mut TrashRecord) -> io::Result<PathBuf> {
        let _ = (root, trashed);
        Err(tree::unsupported())
    }

    /// Whether the entry `trashed` records is still where it says in the
    /// Trash (fe-project `fs_ops::Trashed::in_trash`).
    fn in_trash(&self, trashed: &TrashRecord) -> io::Result<bool> {
        let _ = trashed;
        Err(tree::unsupported())
    }

    /// Whether there's an entry at `path`, a symlink counting as one
    /// (fe-project `fs_ops::exists`).
    fn exists(&self, root: &Path, path: &Path) -> io::Result<bool> {
        let _ = (root, path);
        Err(tree::unsupported())
    }

    /// Empties the regular file at `path` in place, so it keeps its owner,
    /// permissions and attributes (fe-project `fs_ops::open_truncated`,
    /// without the handle).
    fn truncate(&self, root: &Path, path: &Path) -> io::Result<()> {
        let _ = (root, path);
        Err(tree::unsupported())
    }

    // A project-wide replace's reads and writes of files not open, beneath
    // the folder it searched: opened from that folder a component at a
    // time, following no symlink and waiting on no FIFO, the folder itself
    // reached from the file system's root so and checked to be the one
    // [`FsHost::beneath`] took. Their local impl is fe-workbench's
    // `search_replace`, today's code, which the workbench's local hosts
    // have; a host that has none of them fails each, as [`LocalFs`] does.

    /// The folder at `root`, for the calls below: `root` resolved, and what
    /// the folder is now.
    fn beneath(&self, root: &Path) -> io::Result<Beneath> {
        let _ = root;
        Err(tree::unsupported())
    }

    /// Whether `rel`, relative to `beneath`'s folder, is still a regular
    /// file beneath it.
    fn check_beneath(&self, beneath: &Beneath, rel: &Path) -> Result<(), BeneathRefused> {
        let _ = (beneath, rel);
        Err(BeneathRefused::Unsupported)
    }

    /// The regular file at `rel` beneath `beneath`'s folder and its stamp,
    /// taken from the open file before reading.
    fn read_beneath(
        &self,
        beneath: &Beneath,
        rel: &Path,
    ) -> Result<(Vec<u8>, DiskStamp), BeneathRefused> {
        let _ = (beneath, rel);
        Err(BeneathRefused::Unsupported)
    }

    /// Replaces the file at `rel` beneath `beneath`'s folder with `bytes`,
    /// as a save does (a new file beside it, written, synced and given its
    /// permissions, renamed over it), through the folder opened beneath the
    /// project, so it writes there or nowhere. The file must still be the
    /// one with stamp `read`, and right before the rename the folder still
    /// the one beneath the project at that path; else nothing is written.
    /// Returns the new file's stamp.
    fn write_beneath(
        &self,
        beneath: &Beneath,
        rel: &Path,
        bytes: &[u8],
        read: DiskStamp,
    ) -> Result<DiskStamp, BeneathRefused> {
        let _ = (beneath, rel, bytes, read);
        Err(BeneathRefused::Unsupported)
    }
}

/// The hosts a window works through, one per trait (D § 5): today's code
/// for a local window, whose set is fe-project's `local_hosts`, since the
/// tree's operations, the watch and the search are fe-project's, with the
/// pty host it's given (fe-terminal's `LocalPty`). Cheap to clone.
#[derive(Clone)]
pub struct HostSet {
    pub fs: Arc<dyn FsHost>,
    pub watch: Arc<dyn WatchHost>,
    pub search: Arc<dyn SearchHost>,
    pub process: Arc<dyn ProcessHost>,
    pub pty: Arc<dyn PtyHost>,
}

impl fmt::Debug for HostSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostSet").finish_non_exhaustive()
    }
}
