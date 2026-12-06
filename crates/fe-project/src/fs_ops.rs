//! File operations on the project tree: create a file or a folder, rename,
//! duplicate, move to the Trash and empty a file, all kept under the project
//! root.
//!
//! Every path is resolved under the root through directory handles opened a
//! component at a time without following a symlink, as
//! [`crate::open_file_under`] opens, and every change is made through those
//! handles with the `*at` calls. A path that would leave the root, through a
//! `..` or through a symlinked folder, is refused with
//! [`io::ErrorKind::InvalidInput`], whenever the link appeared.
//!
//! A path is absolute under the root or relative to it, as
//! [`crate::FileTree::find`] takes one. The root itself must be reachable
//! without a symlink: canonicalize one reached through a link first (the
//! tree's [`crate::FileTree::root_path`] is canonical). The paths returned
//! are absolute: the root joined with the names below it.

use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fmt,
    fs::File,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
};
#[cfg(unix)]
use std::{
    ffi::{CStr, CString, c_int},
    fs::Permissions,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, PermissionsExt},
        },
    },
};

use crate::listing::{self, Access, EntryKind, Identity};
use kiln_l10n::tr;

/// Why a name typed for a new or renamed entry is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    /// No name at all.
    Empty,
    /// A component that is `.`.
    Dot,
    /// A component that is `..`.
    DotDot,
    /// A NUL anywhere in the name.
    Nul,
    /// An empty component: a leading `/`, or two in a row.
    EmptyComponent,
    /// A `/` in a name that must be a single component, as a rename's.
    Separator,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&match self {
            Self::Empty => kiln_l10n::tr!("project-name-empty"),
            Self::Dot => kiln_l10n::tr!("project-name-dot"),
            Self::DotDot => kiln_l10n::tr!("project-name-dot-dot"),
            Self::Nul => kiln_l10n::tr!("project-name-nul"),
            Self::EmptyComponent => kiln_l10n::tr!("project-name-empty-component"),
            Self::Separator => kiln_l10n::tr!("project-name-separator"),
        })
    }
}

impl std::error::Error for NameError {}

impl From<NameError> for io::Error {
    fn from(err: NameError) -> Self {
        io::Error::new(io::ErrorKind::InvalidInput, err)
    }
}

/// A separator in a typed name: `/`, and on Windows `\` too, which no
/// Windows name can hold.
fn is_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// Checks a name typed for a new entry. It may hold `/`s to name the folders
/// to create above it, nvim-tree style (`a/b/c.rs`), and end with one `/` to
/// name a folder. It is refused if it is empty or holds a NUL, or if a
/// component between the `/`s is empty, `.` or `..`. On Windows a `\`
/// separates them too.
pub fn validate_name(name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.contains('\0') {
        return Err(NameError::Nul);
    }
    let body = name.strip_suffix(is_separator).unwrap_or(name);
    for component in body.split(is_separator) {
        match component {
            "" => return Err(NameError::EmptyComponent),
            "." => return Err(NameError::Dot),
            ".." => return Err(NameError::DotDot),
            _ => {}
        }
    }
    Ok(())
}

/// [`validate_name`] for a name that must be a single component.
fn validate_component(name: &str) -> Result<(), NameError> {
    validate_name(name)?;
    if name.contains(is_separator) {
        return Err(NameError::Separator);
    }
    Ok(())
}

/// Creates file `name` in folder `dir`, with any folders `name` names above
/// it (`a/b/c.rs`); a `name` that ends in `/` creates a folder instead, as
/// [`create_dir`] does. Returns the new entry's path.
///
/// An existing target fails with [`io::ErrorKind::AlreadyExists`], and a file
/// or symlink where a folder should be fails too, both before anything is
/// created. Should creating fail midway, the folders made are removed again:
/// those it made, not ones another process put in their place or in them.
pub fn create_file(root: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    create_file_with(root, dir, name, b"")
}

/// [`create_file`], with `contents` written into the new file through the
/// handle that made it, so they never land in anything else found at its
/// path. A `name` ending in `/` makes a folder, as there, and writes
/// nothing. Should writing fail, the file goes again with the folders made
/// for it, unless another has taken its place.
pub fn create_file_with(
    root: &Path,
    dir: &Path,
    name: &str,
    contents: &[u8],
) -> io::Result<PathBuf> {
    let folder = name.ends_with(is_separator);
    let contents = if folder { &[][..] } else { contents };
    create(root, dir, name, contents, folder).map(|created| created.path)
}

/// Creates folder `name` in folder `dir`, with any folders `name` names above
/// it (`a/b/c`); a trailing `/` is allowed. Otherwise as [`create_file`].
pub fn create_dir(root: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    create(root, dir, name, b"", true).map(|created| created.path)
}

use fe_host::TrashRecord;
pub use fe_host::{Created, EntryId, Placed};

/// What the entry at `path` is now, a symlink itself rather than its target.
#[cfg(unix)]
pub fn entry_identity(path: &Path) -> io::Result<EntryId> {
    std::fs::symlink_metadata(path).map(|meta| listing::entry_of(&meta))
}

/// `id`'s entry `name` in `dir` with its birth time, if it is still the entry
/// `id` says; else `id` as it is.
fn entry_with(dir: &File, name: &OsStr, id: Identity) -> EntryId {
    match listing::entry_at(dir, name) {
        Ok(entry) if (entry.dev, entry.ino) == id => entry,
        _ => EntryId::without_born(id),
    }
}

/// [`create_file`], or with `folder` [`create_dir`], saying what it made.
///
/// **Known limit** (same-user races are outside fs_ops's threat model,
/// as its create and copy cleanup and the Trash already assume): no call
/// makes a folder and opens it at once, so a folder made is looked up by
/// name right after `mkdir`, and counts as made only once a handle opened
/// on it agrees and finds it empty; one that doesn't is never recorded, and
/// the create fails ([`io::ErrorKind::AlreadyExists`]). A folder another
/// process of the same user swaps in at that instant is still taken for
/// the create's should it be empty too. Undoing the create then moves that
/// folder to the Trash: never deleted, and redo puts it back.
pub fn create_recorded(root: &Path, dir: &Path, name: &str, folder: bool) -> io::Result<Created> {
    create_recorded_with(root, dir, name, b"", folder)
}

/// [`create_recorded`], with `contents` written into a new file as in
/// [`create_file_with`].
pub fn create_recorded_with(
    root: &Path,
    dir: &Path,
    name: &str,
    contents: &[u8],
    folder: bool,
) -> io::Result<Created> {
    let folder = folder || name.ends_with(is_separator);
    let contents = if folder { &[][..] } else { contents };
    create(root, dir, name, contents, folder)
}

fn create(
    root: &Path,
    dir: &Path,
    name: &str,
    contents: &[u8],
    folder: bool,
) -> io::Result<Created> {
    validate_name(name)?;
    let root = Root::open(root)?;
    let dir_names = names_under(&root.path, dir)?;
    let names: Vec<&OsStr> = name
        .strip_suffix(is_separator)
        .unwrap_or(name)
        .split(is_separator)
        .map(OsStr::new)
        .collect();
    let (last, above) = names.split_last().expect("a valid name has a component");
    let mut path = root.path.clone();
    path.extend(dir_names.iter().chain(&names));

    // Open the folders that exist without creating anything, so an existing
    // target, or a file where a folder should be, changes nothing.
    let mut parent = root.open_dir(&dir_names)?;
    let mut existing = 0;
    for name in above {
        match open_subdir(&parent, name) {
            Ok(dir) => parent = dir,
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(err),
        }
        existing += 1;
    }
    if existing == above.len() && listing::stat_at(&parent, last).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            tr!("project-io-name-exists").to_string(),
        ));
    }

    // The folders made, each with its parent and what it is, to remove should
    // a later step fail: recorded as soon as it is made, before anything that
    // can fail opens it, so that is all that is removed. One that can't be
    // looked up is not known to be ours, and is kept.
    let mut made: Vec<(File, &OsStr, Identity)> = Vec::new();
    // Which of `names` is the first folder made, and what it is.
    let mut first_made: Option<(usize, Identity)> = None;
    let result = (|| {
        reach(Point::Making)?;
        for (at, name) in above.iter().enumerate().skip(existing) {
            match mkdir_at(&parent, name, 0o777) {
                Ok(()) => {
                    reach(Point::Recording)?;
                    let (id, dir) = confirm_made_dir(&parent, name)?;
                    first_made.get_or_insert((at, id));
                    made.push((parent, name, id));
                    parent = dir;
                }
                // Made since it was looked for: use it, but it isn't ours.
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    parent = open_subdir(&parent, name)?;
                }
                Err(err) => return Err(err),
            }
        }
        reach(Point::Parents)?;
        if folder {
            mkdir_at(&parent, last, 0o777)?;
            reach(Point::Recording)?;
            let (id, _) = confirm_made_dir(&parent, last)?;
            Ok((id, entry_with(&parent, last, id)))
        } else {
            let mut file = create_new_file(&parent, last, 0o666)?;
            let id = listing::identity(&file)?;
            let entry = entry_with(&parent, last, id);
            if contents.is_empty() {
                return Ok((id, entry));
            }
            file.write_all(contents)
                .inspect_err(|_| {
                    // Only the file this made, as it was made.
                    let there = listing::stat_at(&parent, last).ok().map(|stat| stat.id);
                    if there == Some(id) {
                        remove_at(&parent, last, false).ok();
                    }
                })
                .map(|()| (id, entry))
        }
    })();
    if result.is_err() {
        let owned: Owned = made.iter().map(|(_, _, id)| *id).collect();
        for (parent, name, _) in made.iter().rev() {
            // Only a folder this made, and only once it is empty: never
            // anything else's, there or put in its place.
            discard(parent, name, &owned);
        }
    }
    let (_, entry) = result?;
    // The first folder made, below those that were there.
    let first = match first_made {
        Some((at, id)) => {
            let mut first = root.path.clone();
            first.extend(dir_names.iter().chain(&names[..=at]));
            let id = match made.first() {
                Some((above, name, _)) => entry_with(above, name, id),
                None => EntryId::without_born(id),
            };
            Placed { path: first, id }
        }
        None => Placed {
            path: path.clone(),
            id: entry,
        },
    };
    Ok(Created { path, first })
}

/// Opens the file at `path` for writing and empties it, as a create that
/// overwrites it does, and returns it. The file stays the same file, so it
/// keeps its owner, group, permissions, ACLs and extended attributes (and
/// its other hard links see it emptied).
///
/// It is found through the root's handles, and opened from its folder's
/// without following a symlink: a symlinked folder on the way fails with
/// [`io::ErrorKind::InvalidInput`], as a symlink in its place does, whenever
/// it appeared. Anything but a regular file, such as a FIFO, fails with
/// [`io::ErrorKind::InvalidInput`] too, before it is emptied, and a folder
/// with [`io::ErrorKind::IsADirectory`]. A missing file fails with
/// [`io::ErrorKind::NotFound`]: this never creates one.
pub fn open_truncated(root: &Path, path: &Path) -> io::Result<File> {
    let root = Root::open(root)?;
    let target = root.resolve(path)?;
    reach(Point::Truncating)?;
    let file = open_for_writing(&target.parent, target.name).map_err(|err| {
        if listing::is_symlink_error(&err) {
            invalid(tr!("project-io-symlink-outside-root").to_string())
        } else {
            err
        }
    })?;
    if !file.metadata()?.is_file() {
        return Err(invalid(tr!("project-io-not-regular-file").to_string()));
    }
    file.set_len(0)?;
    Ok(file)
}

/// Renames the entry at `from` to `new_name` in the same folder, and returns
/// its new path. `new_name` is a single component.
///
/// An existing target fails with [`io::ErrorKind::AlreadyExists`], checked
/// atomically with the rename, except the entry itself under another case on
/// a case-insensitive volume (`readme.md` to `README.md`): that rename is
/// made through a temporary name. Never replaces anything: where the file
/// system can't rename without replacing, the rename fails with
/// [`io::ErrorKind::Unsupported`].
pub fn rename(root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
    validate_component(new_name)?;
    let root = Root::open(root)?;
    let target = root.resolve(from)?;
    let new = OsStr::new(new_name);
    let to = target.path.with_file_name(new);
    let source = listing::stat_at(&target.parent, target.name)?;
    if target.name == new {
        return Ok(to);
    }
    match rename_noreplace(&target.parent, target.name, &target.parent, new) {
        Ok(()) => Ok(to),
        Err(err)
            if err.kind() == io::ErrorKind::AlreadyExists
                && listing::stat_at(&target.parent, new)
                    .is_ok_and(|found| found.id == source.id) =>
        {
            // `new` finds the entry itself: the volume ignores case (or it is
            // a hard link, which the second rename below then finds).
            rename_through_temp(&target.parent, target.name, new)?;
            Ok(to)
        }
        Err(err) => Err(err),
    }
}

/// Renames `old` to `new` in `dir` through a temporary name, for a rename
/// that only changes case. Puts `old` back if `new` turns out to be taken.
fn rename_through_temp(dir: &File, old: &OsStr, new: &OsStr) -> io::Result<()> {
    let temp = rename_to_temp(dir, old, "rename")?;
    rename_noreplace(dir, &temp, dir, new).inspect_err(|_| {
        let _ = rename_noreplace(dir, &temp, dir, old);
    })
}

/// Renames `old` in `dir` to a free temporary name for `what`, and returns
/// that name.
fn rename_to_temp(dir: &File, old: &OsStr, what: &str) -> io::Result<OsString> {
    for attempt in 0..100 {
        // Not built from `old`, which may be as long as a name can be.
        let name = OsString::from(format!(".fastedit-{what}-{}-{attempt}", std::process::id()));
        match rename_noreplace(dir, old, dir, &name) {
            Ok(()) => return Ok(name),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        tr!("project-io-no-temp-name").to_string(),
    ))
}

/// Moves the entries at `paths` to the system Trash: the Finder's on macOS,
/// the freedesktop.org trash on Linux. Nothing is ever deleted outright. An
/// entry inside another one given goes with it. Should one fail, those before
/// it stay in the Trash.
///
/// Every entry is found through the root's handles first, so one outside the
/// root, or reached through a symlinked folder, is refused before anything
/// moves. Each is then found again as it is moved, and moved by what was
/// found, not by its path: on Linux renamed into the trash from its folder's
/// handle, and on macOS trashed through a file reference URL checked to name
/// the entry the handles found. A folder swapped for a symlink in between
/// can't lead the move out of the root.
pub fn trash(root: &Path, paths: &[impl AsRef<Path>]) -> io::Result<()> {
    trash_recorded(root, paths).map(drop)
}

/// An entry [`trash_recorded`] moved to the Trash: where it was, and where
/// in the Trash it went, if the system said, for [`restore`] to put it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// Absolute, under the root, as the root was given.
    path: PathBuf,
    /// Where it is in the Trash.
    at: Option<PathBuf>,
    /// What it is, so another entry found there isn't taken for it.
    id: Identity,
    /// The same with its birth time, as [`Trashed::id`] gives it.
    entry: EntryId,
}

impl Trashed {
    /// Where the entry was, under the root.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Where it is in the Trash, if the system said: on macOS, and in test
    /// builds' trash. The freedesktop.org and Windows trashes aren't
    /// followed, so their entries can't be put back.
    pub fn location(&self) -> Option<&Path> {
        self.at.as_deref()
    }

    /// What the entry is, as it is in the Trash and once it's put back.
    pub fn id(&self) -> EntryId {
        self.entry
    }

    /// Whether the entry is still where the record says in the Trash, as
    /// it was trashed: `Err` if that can't be told now.
    pub fn in_trash(&self) -> io::Result<bool> {
        let Some(at) = self.at.as_deref() else {
            return Ok(false);
        };
        let (dir, name) = match open_parent(at) {
            Ok(found) => found,
            Err(err) if is_missing(&err) => return Ok(false),
            Err(err) => return Err(err),
        };
        match listing::entry_at(&dir, name) {
            Ok(entry) => Ok(entry == self.entry),
            Err(err) if is_missing(&err) => Ok(false),
            Err(err) => Err(err),
        }
    }
}

/// The record a host's [`fe_host::FsHost::trash_recorded`] gives.
impl From<Trashed> for TrashRecord {
    fn from(trashed: Trashed) -> Self {
        TrashRecord {
            path: trashed.path,
            at: trashed.at,
            id: trashed.entry,
        }
    }
}

/// The entry a host's record names. Its device and inode are its
/// [`EntryId`]'s, as [`trash_recorded`] records them.
impl From<TrashRecord> for Trashed {
    fn from(record: TrashRecord) -> Self {
        Trashed {
            path: record.path,
            at: record.at,
            id: (record.id.dev, record.id.ino),
            entry: record.id,
        }
    }
}

/// Whether the system Trash says where [`trash_recorded`] put an entry, so
/// [`restore`] can put it back: on macOS. Not the freedesktop.org trash nor
/// the Recycle Bin, which aren't followed. In test builds, whose trash is
/// the test trash, see [`restores_from_trash`].
pub const SYSTEM_TRASH_RESTORES: bool = cfg!(target_os = "macos");

/// Whether what [`trash_recorded`] moves can be put back ([`restore`]):
/// [`SYSTEM_TRASH_RESTORES`], or in test builds (`cfg(test)` or the
/// `test-support` feature) always, as they move to the test trash.
pub const fn restores_from_trash() -> bool {
    SYSTEM_TRASH_RESTORES || cfg!(any(test, feature = "test-support"))
}

/// [`trash`], saying where each entry moved went: one [`Trashed`] for each
/// entry moved (an entry inside another one given goes with it, and has
/// none of its own), in the order of their paths.
pub fn trash_recorded(root: &Path, paths: &[impl AsRef<Path>]) -> io::Result<Vec<Trashed>> {
    let root = Root::open(root)?;
    // Each folder's handle is closed again, so a long selection doesn't hold
    // one open per entry.
    let mut full = Vec::with_capacity(paths.len());
    for path in paths {
        let target = root.resolve(path.as_ref())?;
        listing::stat_at(&target.parent, target.name)?;
        full.push(target.path);
    }
    full.sort();
    full.dedup_by(|inner, outer| inner.starts_with(outer));
    let mut trashed = Vec::with_capacity(full.len());
    for path in full {
        let target = root.resolve(&path)?;
        let id = listing::stat_at(&target.parent, target.name)?.id;
        let entry = entry_with(&target.parent, target.name, id);
        let at = trash_target(&target)?;
        #[cfg(any(test, feature = "test-support"))]
        let at = at.or_else(|| in_test_trash(&target, id));
        trashed.push(Trashed {
            path,
            at,
            id,
            entry,
        });
    }
    Ok(trashed)
}

/// Where the test trash put `target`, which was `id`, if it went there.
#[cfg(any(test, feature = "test-support"))]
fn in_test_trash(target: &Target<'_>, id: Identity) -> Option<PathBuf> {
    if test_trash::real_held() {
        return None;
    }
    let found = |path: &Path| {
        let (dir, name) = open_parent(path)?;
        listing::stat_at(&dir, name)
    };
    test_trash::trashed(target.name)
        .into_iter()
        .find(|path| found(path).is_ok_and(|stat| stat.id == id))
}

/// The folder of absolute `path`, opened a component at a time without
/// following a symlink (to look up what is in it, which a folder whose
/// listing is protected, as the macOS Trash is, allows), and its name.
fn open_parent(path: &Path) -> io::Result<(File, &OsStr)> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(invalid(tr!("project-io-not-absolute").to_string()));
    };
    let dir = listing::open_dirs(folder, Access::Search)
        .map_err(|unreached| unreached.err)?
        .pop()
        .expect("the path's own folder is opened last");
    Ok((dir, name))
}

/// Puts the entry [`trash_recorded`] moved to the Trash back where it was,
/// under the root, and returns its path there. Nothing is ever replaced:
/// should that path be taken now, it fails with
/// [`io::ErrorKind::AlreadyExists`], checked atomically with the move. An
/// entry whose place in the Trash isn't known, or that isn't there any more
/// (emptied, put back already, or something else in its place), fails with
/// [`io::ErrorKind::NotFound`]; so does one whose folder is gone (then
/// [`Trashed::in_trash`] still holds). The folder it goes back to is found
/// through the root's handles.
///
/// The entry is first moved into a folder of this restore's own in the
/// Trash, named unpredictably and only its owner's, and `trashed` follows
/// it there; it's checked there to be the one trashed, moved on from that
/// folder's handle, and checked again where it lands. Should putting it
/// back fail, it goes back to its name in the Trash, and `trashed` with it,
/// or, if that's taken now, stays staged: it's never left where the record
/// doesn't say.
///
/// Once put back, what landed is checked to be the entry checked before
/// it's reported put back. One that isn't, or can't be told to be, is left
/// where it landed, never moved back into the Trash, and the restore fails
/// ([`io::ErrorKind::NotFound`], or the error that kept it from being
/// told), with `trashed` no longer following anything
/// ([`Trashed::location`] is `None`): where the entry checked went isn't
/// known.
///
/// **Known limit** (same-user races are outside fs_ops's threat model,
/// as its create and copy cleanup and the Trash already assume): no call
/// binds a rename to the entry checked, so another process of the same
/// user that swaps the staged entry between its check and the move
/// publishes its own entry instead. That's what the check where it lands
/// finds: it's left alone there, and the restore fails; nothing is
/// deleted.
pub fn restore(root: &Path, trashed: &mut Trashed) -> io::Result<PathBuf> {
    let at = trashed
        .at
        .clone()
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let (dir, name) = open_parent(&at)?;
    let gone = || io::Error::from(io::ErrorKind::NotFound);
    if restore_sees(&dir, name)? != trashed.entry {
        return Err(gone());
    }
    let root = Root::open(root)?;
    let target = root.resolve(&trashed.path)?;
    reach(Point::Restoring)?;
    let (private_name, private) = private_dir(&dir)?;
    let drop_private = || {
        let _ = remove_at(&dir, &private_name, true);
    };
    if let Err(err) = rename_noreplace(&dir, name, &private, name) {
        drop_private();
        return Err(err);
    }
    // From here the record says where the entry is: staged, until it's
    // back under its name in the Trash or put back.
    let staged = at.with_file_name(&private_name).join(name);
    trashed.at = Some(staged);
    let unstage = |trashed: &mut Trashed| {
        if rename_noreplace(&private, name, &dir, name).is_ok() {
            trashed.at = Some(at.clone());
            drop_private();
        }
    };
    let checked = restore_sees(&private, name);
    if checked.as_ref().ok() != Some(&trashed.entry) {
        // Something else staged: it goes back where it was found. Unsure,
        // the entry stays staged, where the record says.
        if checked.is_ok() {
            unstage(trashed);
        }
        return Err(gone());
    }
    reach(Point::Staged)?;
    if let Err(err) = rename_noreplace(&private, name, &target.parent, target.name) {
        unstage(trashed);
        return Err(err);
    }
    let _ = reach(Point::Published);
    // Something put in its place in the staging folder in that instant went
    // instead, or took its place once it landed: the entry published isn't
    // the one checked, or isn't known to be. Whatever is there is left
    // where it is, never moved back into the Trash, and the record follows
    // nothing any more: where the entry checked went isn't known.
    let published = restore_sees(&target.parent, target.name);
    if published.as_ref().ok() != Some(&trashed.entry) {
        trashed.at = None;
        drop_private();
        return Err(match published {
            Err(err) if !is_missing(&err) => err,
            _ => gone(),
        });
    }
    drop_private();
    Ok(target.path)
}

/// The entry `restore` finds at `name` in `dir`, at each of its checks.
fn restore_sees(dir: &File, name: &OsStr) -> io::Result<EntryId> {
    let entry = listing::entry_at(dir, name);
    #[cfg(all(test, unix))]
    let entry = entry.map(undo_race_tests::as_seen);
    entry
}

/// Whether `err` says there's no entry there.
fn is_missing(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Makes a folder of this process's own in `dir`, only its owner's, under
/// a name another can't guess, and opens it: its name and handle.
///
/// **Known limit** (same-user races are outside fs_ops's threat model,
/// as its create and copy cleanup and the Trash already assume): it's
/// looked up by name after `mkdir` and checked through the handle opened on
/// it to be that folder and empty, as [`open_made_dir`] checks, so only an
/// empty folder another process of the same user swaps in at that instant
/// would be taken for it.
fn private_dir(dir: &File) -> io::Result<(OsString, File)> {
    use std::hash::{BuildHasher, Hasher};
    for _ in 0..100 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        let (pid, key) = (std::process::id(), hasher.finish());
        // As `rename_to_temp` names its own, with a key another can't guess.
        let mut name = OsString::from(kiln_l10n::verbatim!(".fastedit-restore-"));
        name.push(format!("{pid}-{key:016x}"));
        match mkdir_at(dir, &name, 0o700) {
            Ok(()) => {
                reach(Point::Recording)?;
                let (_, opened) = confirm_made_dir(dir, &name)?;
                return Ok((name, opened));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        tr!("project-io-no-temp-name").to_string(),
    ))
}

mod host;
pub use host::{LocalTreeFs, local_hosts};

#[cfg(any(test, feature = "test-support"))]
#[path = "fs_ops_test_trash.rs"]
mod test_trash;

/// What tests of this crate and of the crates above it use to keep their
/// trashes out of the user's Trash: in test builds (`cfg(test)` or the
/// `test-support` feature), [`trash`] moves into a test trash of the
/// process's own unless the thread holds [`testing::real_trash`].
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    pub use super::seam::{Boundary, at, fail_at, reached};
    pub use super::test_trash::{RealTrash, real_trash, trash_dir, trashed};
}

/// Where tests can change the disk in the middle of an operation, to check
/// what another process racing it there can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Point {
    /// An entry to trash was checked for the last time and is about to move.
    Checked,
    /// A folder or symlink was made (a create's folder, a copy's folder or
    /// symlink, a restore's staging folder) and is about to be looked up and
    /// recorded.
    Recording,
    /// A folder was made and is about to be opened.
    Opening,
    /// `create` looked for the folders above its entry and is about to
    /// make those it didn't find.
    Making,
    /// `create` made the folders above its entry and is about to make it.
    Parents,
    /// `restore` checked the entry in the Trash and is about to stage it.
    Restoring,
    /// `restore` staged the entry and checked it, and is about to put it
    /// back.
    Staged,
    /// `restore` put the entry back, and is about to check what landed.
    Published,
    /// `open_truncated` opened the folder of its file and is about to open
    /// it.
    Truncating,
    /// A copy made a folder and opened it, and is about to fill it.
    Made,
    /// A copy is complete, and its folders are about to get their
    /// permissions.
    Copied,
    /// A paste opened the folder it goes in and checked it isn't inside
    /// the entry, and is about to copy or move the entry there.
    Pasting,
    /// The `.trashinfo` of an entry to trash was written, and the entry is
    /// about to move.
    #[cfg(target_os = "linux")]
    Recorded,
    /// Cleanup checked an entry it staged to remove and is about to act on
    /// it.
    Discarding,
    /// A folder its owner can't read was opened as a path and checked, and
    /// is about to be given its owner's access.
    #[cfg(target_os = "linux")]
    Owning,
}

/// Runs what a test set to happen at `point`, which may fail in place of the
/// step that follows.
fn reach(point: Point) -> io::Result<()> {
    #[cfg(test)]
    race_tests::reach(point)?;
    #[cfg(any(test, feature = "test-support"))]
    seam::reach(point)?;
    let _ = point;
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
mod seam;

/// Trashes `target` with `NSFileManager`, which needs no Automation
/// permission (the Finder would), through a file reference URL: it names the
/// entry by volume and file id rather than by path, and is checked to name
/// the entry found through the handles before it is used.
#[cfg(target_os = "macos")]
fn trash_target(target: &Target<'_>) -> io::Result<Option<PathBuf>> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let path = target
        .path
        .to_str()
        .ok_or_else(|| invalid(tr!("project-io-path-not-utf8").to_string()))?;
    let folder_path = target
        .path
        .parent()
        .and_then(Path::to_str)
        .ok_or_else(|| invalid(tr!("project-io-path-not-utf8").to_string()))?;
    let reference_url = |path: &str| {
        NSURL::fileURLWithPath(&NSString::from_str(path))
            .fileReferenceURL()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    tr!("project-io-no-file-reference").to_string(),
                )
            })
    };
    let reference = reference_url(path)?;
    let folder = reference_url(folder_path)?;
    let seen = |url: &NSURL, stat| {
        Some(Seen {
            url: reference_ids(&url.absoluteString()?.to_string())?,
            stat,
        })
    };
    let entry_stat = listing::stat_at(&target.parent, target.name)?.id;
    let folder_stat = listing::identity(&target.parent)?;
    let named = seen(&reference, entry_stat)
        .zip(seen(&folder, folder_stat))
        .is_some_and(|(entry, folder)| names_the_entry(entry, folder));
    if !named {
        return Err(invalid(tr!("project-io-path-no-longer-leads").to_string()));
    }
    reach(Point::Checked)?;
    #[cfg(any(test, feature = "test-support"))]
    if !test_trash::reaching_real() {
        return test_trash::move_into(target).map(|()| None);
    }
    let mut resulting = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&reference, Some(&mut resulting))
        .map_err(|err| io::Error::other(err.localizedDescription().to_string()))?;
    // Where it went, for it to be put back.
    Ok(resulting.and_then(|url| Some(PathBuf::from(url.path()?.to_string()))))
}

/// One entry as its file reference URL names it (volume id, file id) and as
/// its handle names it (`st_dev`, inode). The two volume numberings differ
/// and are never compared with each other.
#[cfg(any(target_os = "macos", test))]
struct Seen {
    url: (i32, u64),
    stat: (u64, u64),
}

/// Whether the reference URL of `entry` names the entry found through the
/// handles under `folder`: each URL's file id is its handle's inode, the URLs
/// name one volume, and the handles are on one device.
#[cfg(any(target_os = "macos", test))]
fn names_the_entry(entry: Seen, folder: Seen) -> bool {
    entry.url.1 == entry.stat.1
        && folder.url.1 == folder.stat.1
        && entry.url.0 == folder.url.0
        && entry.stat.0 == folder.stat.0
}

/// The volume and file ids a file reference URL names:
/// `file:///.file/id=<volume>.<file>`, with a `/` after a folder's.
#[cfg(any(target_os = "macos", test))]
fn reference_ids(url: &str) -> Option<(i32, u64)> {
    let ids = url.strip_prefix("file:///.file/id=")?;
    let (volume, file) = ids.strip_suffix('/').unwrap_or(ids).split_once('.')?;
    // Written signed or unsigned, it is 32 bits.
    let volume = volume.parse::<i64>().ok()? as i32;
    Some((volume, file.parse().ok()?))
}

/// Moves `target` into the freedesktop.org trash of its volume: the home
/// trash (`$XDG_DATA_HOME/Trash`) where it is on the home trash's mount,
/// else `$topdir/.Trash/$uid` (a shared, sticky `.Trash`) or
/// `$topdir/.Trash-$uid` at the top of its mount. The `.trashinfo` file is
/// made first, exclusively, reserving the name in `files`; the entry is then
/// renamed into `files` from its folder's handle.
#[cfg(target_os = "linux")]
fn trash_target(target: &Target<'_>) -> io::Result<Option<PathBuf>> {
    #[cfg(any(test, feature = "test-support"))]
    if !test_trash::reaching_real() {
        reach(Point::Checked)?;
        return test_trash::move_into(target).map(|()| None);
    }
    let volume = freedesktop::Volume::of(&target.parent)?;
    // The home trash records the entry's absolute path; a volume's, its path
    // below the volume's top, so it still restores with the volume mounted
    // elsewhere.
    let (trash, recorded) = match freedesktop::home_trash() {
        Ok(home) if home.volume == volume => (home.open()?, target.path.clone()),
        _ => {
            let (trash, climbed) = freedesktop::volume_trash(&target.parent, &volume)?;
            (trash, freedesktop::below_top(&target.path, climbed))
        }
    };
    reach(Point::Checked)?;
    // Not followed: an entry can't be put back from the freedesktop trash.
    freedesktop::move_into(&trash, target, &recorded).map(|()| None)
}

/// Moves `target` to the Recycle Bin with the shell, which takes a path: the
/// entry is checked through its folder's handle to be the one found, but the
/// shell then finds it by path again. Where a drive has no Recycle Bin, the
/// shell asks before deleting it for good.
#[cfg(windows)]
fn trash_target(target: &Target<'_>) -> io::Result<Option<PathBuf>> {
    #[cfg(any(test, feature = "test-support"))]
    if !test_trash::reaching_real() {
        reach(Point::Checked)?;
        return test_trash::move_into(target).map(|()| None);
    }
    listing::stat_at(&target.parent, target.name)?;
    reach(Point::Checked)?;
    // Not followed: an entry can't be put back from the Recycle Bin.
    crate::win::recycle(&target.path).map(|()| None)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn trash_target(_: &Target<'_>) -> io::Result<Option<PathBuf>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        tr!("project-io-no-trash").to_string(),
    ))
}

#[cfg(target_os = "linux")]
mod freedesktop {
    use std::{
        ffi::OsString,
        fs::{self, File},
        io::{self, Read, Write},
        os::{
            fd::AsRawFd,
            unix::{
                ffi::{OsStrExt, OsStringExt},
                fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
            },
        },
        path::{Path, PathBuf},
    };

    use super::{
        NAME_MAX, Owned, Point, Target, check, cut, discard, mkdir_at, open_dir_at, open_in, reach,
        rename_noreplace,
    };
    use crate::listing::{self, Access};
    use kiln_l10n::tr;

    /// Where an entry can be renamed to: the same device, and the same mount
    /// (a rename between two mounts fails, even of one file system).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct Volume {
        dev: u64,
        /// The mount's id, as `statx` and `/proc/self/fdinfo` both give it.
        mount: u64,
    }

    impl Volume {
        /// The volume of open file `file`. Its mount is the one `statx` tells
        /// (Linux 5.8) or, where `statx` fails or leaves `STATX_MNT_ID` out,
        /// the one the descriptor's `/proc/self/fdinfo` entry tells. Where
        /// neither tells it, it fails with [`io::ErrorKind::Unsupported`]
        /// rather than take `file` for being on any mount of its device: a
        /// bind mount of one file system is another mount, which an entry
        /// can't be renamed into.
        pub(super) fn of(file: &File) -> io::Result<Self> {
            let metadata = file.metadata()?;
            let mount = match statx_mount(file) {
                Some(mount) => mount,
                None => fdinfo_mount(file, metadata.ino()).map_err(|err| {
                    io::Error::new(
                        io::ErrorKind::Unsupported,
                        tr!("project-io-mount-unknown", detail = err.to_string()).to_string(),
                    )
                })?,
            };
            Ok(Self {
                dev: metadata.dev(),
                mount,
            })
        }
    }

    /// The id of the mount open file `file` is on, where `statx` tells it.
    fn statx_mount(file: &File) -> Option<u64> {
        #[cfg(test)]
        let fault = super::race_tests::FAULT.get();
        #[cfg(test)]
        if matches!(
            fault,
            super::race_tests::Fault::StatxFails | super::race_tests::Fault::Unidentified
        ) {
            return None;
        }
        let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
        // SAFETY: `file` is an open descriptor, the empty path is
        // NUL-terminated and `stat` is valid for writes of a `statx`.
        check(unsafe {
            libc::statx(
                file.as_raw_fd(),
                c"".as_ptr(),
                libc::AT_EMPTY_PATH,
                libc::STATX_MNT_ID,
                stat.as_mut_ptr(),
            )
        })
        .ok()?;
        // SAFETY: `statx` succeeded, so it filled `stat`.
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut stat = unsafe { stat.assume_init() };
        #[cfg(test)]
        if fault == super::race_tests::Fault::NoMountId {
            stat.stx_mask &= !libc::STATX_MNT_ID;
        }
        (stat.stx_mask & libc::STATX_MNT_ID != 0).then_some(stat.stx_mnt_id)
    }

    /// The id of the mount open file `file`, inode `ino`, is on, from its
    /// descriptor's `/proc/self/fdinfo` entry (Linux 3.15): read only from a
    /// procfs, and only should the entry name inode `ino` where it names one
    /// (Linux 5.14).
    fn fdinfo_mount(file: &File, ino: u64) -> io::Result<u64> {
        #[cfg(test)]
        if super::race_tests::FAULT.get() == super::race_tests::Fault::Unidentified {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no fdinfo"));
        }
        let mut info = File::open(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))?;
        let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `info` is an open descriptor and `stat` is valid for
        // writes of a `libc::statfs`.
        check(unsafe { libc::fstatfs(info.as_raw_fd(), stat.as_mut_ptr()) })?;
        // SAFETY: `fstatfs` succeeded, so it filled `stat`.
        let stat = unsafe { stat.assume_init() };
        // Their types differ from one architecture to another.
        #[allow(clippy::unnecessary_cast)]
        if stat.f_type as i64 != libc::PROC_SUPER_MAGIC as i64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                tr!("project-io-mount-not-procfs").to_string(),
            ));
        }
        let mut text = String::new();
        info.read_to_string(&mut text)?;
        fdinfo_mount_in(&text, ino)
    }

    /// The mount id in fdinfo `text`, should it be for inode `ino`.
    pub(super) fn fdinfo_mount_in(text: &str, ino: u64) -> io::Result<u64> {
        let field = |key: &str| {
            text.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                (name == key).then(|| value.trim().parse::<u64>().ok())
            })
        };
        let bad = |what: kiln_l10n::SharedString| {
            io::Error::new(io::ErrorKind::InvalidData, what.to_string())
        };
        match field("ino") {
            Some(Some(found)) if found == ino => {}
            None => {}
            Some(_) => return Err(bad(tr!("project-io-mount-fdinfo-other-file"))),
        }
        field("mnt_id")
            .flatten()
            .ok_or_else(|| bad(tr!("project-io-mount-no-mount-id")))
    }

    /// The home trash: where it is, and the volume it is (or would be) on.
    pub(super) struct HomeTrash {
        path: PathBuf,
        pub(super) volume: Volume,
    }

    impl HomeTrash {
        /// Opens the home trash, making it if need be.
        pub(super) fn open(&self) -> io::Result<File> {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.path)?;
            open_path(&self.path)
        }
    }

    fn open_path(path: &Path) -> io::Result<File> {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(path)
    }

    pub(super) fn home_trash() -> io::Result<HomeTrash> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|home| !home.is_empty())
                    .map(|home| Path::new(&home).join(".local/share"))
            })
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    tr!("project-io-no-home").to_string(),
                )
            })?;
        let path = data.join("Trash");
        // The volume of the nearest folder there is, should it not exist yet.
        let nearest = path
            .ancestors()
            .find_map(|dir| open_path(dir).ok())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    tr!("project-io-no-home").to_string(),
                )
            })?;
        let volume = Volume::of(&nearest)?;
        Ok(HomeTrash { path, volume })
    }

    /// The trash at the top of the mount `dir` is on, made if need be, and
    /// how many folders above `dir` that top is.
    pub(super) fn volume_trash(dir: &File, volume: &Volume) -> io::Result<(File, usize)> {
        let mut top = dir.try_clone()?;
        let mut climbed = 0;
        loop {
            let up = listing::open_at(&top, "..".as_ref(), Access::Search)?;
            if Volume::of(&up)? != *volume || listing::identity(&up)? == listing::identity(&top)? {
                break;
            }
            top = up;
            climbed += 1;
        }
        // SAFETY: always safe to call.
        let uid = unsafe { libc::getuid() };
        let owned = |dir: &File| dir.metadata().is_ok_and(|meta| meta.uid() == uid);
        let uid_name = OsString::from(uid.to_string());
        // A shared `.Trash`, made by an administrator: a sticky folder.
        if let Ok(shared) = open_dir_at(&top, ".Trash".as_ref(), Access::Search)
            && shared
                .metadata()
                .is_ok_and(|meta| meta.mode() & libc::S_ISVTX != 0)
        {
            let _ = mkdir_at(&shared, &uid_name, 0o700);
            if let Ok(own) = open_dir_at(&shared, &uid_name, Access::Search)
                && owned(&own)
            {
                return Ok((own, climbed));
            }
        }
        let name = OsString::from(format!(".Trash-{uid}"));
        match mkdir_at(&top, &name, 0o700) {
            Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
            _ => {}
        }
        let own = open_dir_at(&top, &name, Access::Search)?;
        if !owned(&own) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                tr!("project-io-trash-not-yours").to_string(),
            ));
        }
        Ok((own, climbed))
    }

    /// Entry `path`, whose folder is `climbed` folders below its volume's
    /// top, relative to that top, as a volume trash records it.
    pub(super) fn below_top(path: &Path, climbed: usize) -> PathBuf {
        let names: Vec<_> = path.iter().filter(|name| *name != "/").collect();
        let below = names.len().saturating_sub(climbed + 1);
        names[below..].iter().collect()
    }

    /// Moves `target` into `trash`, recording that it was at `recorded`.
    pub(super) fn move_into(trash: &File, target: &Target<'_>, recorded: &Path) -> io::Result<()> {
        let files = make_and_open(trash, "files")?;
        let info = make_and_open(trash, "info")?;
        // Room for a number and `.trashinfo` in a name.
        let base = cut(
            target.name.as_bytes(),
            NAME_MAX - ".trashinfo".len() - ".9999".len(),
        )
        .to_vec();
        let contents = format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            percent_encode(recorded.as_os_str().as_bytes()),
            deletion_date(),
        );
        for n in 1..10_000u32 {
            let mut name = base.clone();
            if n > 1 {
                name.extend_from_slice(format!(".{n}").as_bytes());
            }
            let name = OsString::from_vec(name);
            let mut info_name = name.clone();
            info_name.push(".trashinfo");
            let flags =
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let mut file = match open_in(&info, &info_name, flags, 0o600) {
                Ok(file) => file,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            };
            let moved = file.write_all(contents.as_bytes()).and_then(|()| {
                reach(Point::Recorded)?;
                rename_noreplace(&target.parent, target.name, &files, &name)
            });
            match moved {
                Ok(()) => return Ok(()),
                Err(err) => {
                    // The `.trashinfo` written, not one put in its place.
                    if let Ok(id) = listing::identity(&file) {
                        discard(&info, &info_name, &Owned::from([id]));
                    }
                    if err.kind() != io::ErrorKind::AlreadyExists {
                        return Err(err);
                    }
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            tr!("project-io-no-trash-name").to_string(),
        ))
    }

    fn make_and_open(dir: &File, name: &str) -> io::Result<File> {
        match mkdir_at(dir, name.as_ref(), 0o700) {
            Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
            _ => {}
        }
        open_dir_at(dir, name.as_ref(), Access::Search)
    }

    /// `path` escaped as the trash spec's `Path` key wants: as a URI path.
    fn percent_encode(path: &[u8]) -> String {
        let mut out = String::with_capacity(path.len());
        for &byte in path {
            if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
                out.push(char::from(byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }

    /// Now, local time, as `YYYY-MM-DDThh:mm:ss`.
    fn deletion_date() -> String {
        // SAFETY: a null argument is allowed.
        let now = unsafe { libc::time(std::ptr::null_mut()) };
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        // SAFETY: `now` and `tm` are valid for the call.
        if unsafe { libc::localtime_r(&now, tm.as_mut_ptr()) }.is_null() {
            return String::from("1970-01-01T00:00:00");
        }
        // SAFETY: `localtime_r` succeeded, so it filled `tm`.
        let tm = unsafe { tm.assume_init() };
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        )
    }
}

/// Copies the entry at `path` next to itself, named as the Finder names a
/// copy (`name copy.ext`, then `name copy 2.ext`, …), and returns the copy's
/// path. A folder is copied with everything in it; a symlink is copied as a
/// link, never followed. Duplicating a copy counts on from its number.
///
/// Contents, permission bits, extended attributes (macOS) and a file's
/// modification time are copied. Elsewhere extended attributes are left out.
/// Inside a folder, anything but a file, a folder or a symlink (a FIFO or a
/// socket) is left out. Should copying fail, the partial copy is removed:
/// what it made, not what another process put in it or in its place.
pub fn duplicate(root: &Path, path: &Path) -> io::Result<PathBuf> {
    duplicate_recorded(root, path).map(|copy| copy.path)
}

/// [`duplicate`], saying what the copy is: an entry the copy made.
///
/// **Known limit** (same-user races are outside fs_ops's threat model,
/// as its create and copy cleanup and the Trash already assume): a copied
/// folder or symlink is looked up by name right after `mkdir` or `symlink`
/// makes it, and is the copy's only once a handle opened on it agrees: an
/// empty folder, or a link with no other name pointing where the copy's
/// does (where the platform opens a link itself: macOS and Linux). One that
/// doesn't is never taken for the copy's, and the copy fails
/// ([`io::ErrorKind::AlreadyExists`]). An entry another process of the same
/// user swaps in at that instant is still taken for the copy's should it be
/// as new as the copy's. Undoing the copy then moves that entry to the
/// Trash: never deleted, and redo puts it back.
pub fn duplicate_recorded(root: &Path, path: &Path) -> io::Result<Placed> {
    let root = Root::open(root)?;
    let target = root.resolve(path)?;
    let kind = listing::stat_at(&target.parent, target.name)?.kind;
    let (name, id) = copy_first_free(&target, kind, &target.parent, 1)?;
    let id = entry_with(&target.parent, &name, id);
    Ok(Placed {
        path: target.path.with_file_name(name),
        id,
    })
}

/// Copies the entry at `path` into folder `dir`, as a paste of a copied
/// entry does, and returns the copy's path. It takes its own name there, or
/// should that be taken, the first free one of its copies' names, as
/// [`duplicate`] names them (`name copy.ext`, then `name copy 2.ext`, …):
/// so a copy pasted where it is ends up beside itself. Nothing is ever
/// replaced. Otherwise it copies as [`duplicate`] does.
///
/// A folder can't be copied into itself or a folder in it: that fails with
/// [`io::ErrorKind::InvalidInput`] before anything is made. The folder is
/// checked by what it is, up through its parents, not by how its path is
/// spelled, so another spelling of it (on a volume that ignores case) is
/// refused too. Should it be moved into the entry once checked, the copy
/// still never copies what it has made.
pub fn copy_into(root: &Path, path: &Path, dir: &Path) -> io::Result<PathBuf> {
    copy_into_recorded(root, path, dir).map(|copy| copy.path)
}

/// [`copy_into`], saying what the copy is, with
/// [`duplicate_recorded`]'s known limit.
pub fn copy_into_recorded(root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
    let root = Root::open(root)?;
    let target = root.resolve(path)?;
    let source = listing::stat_at(&target.parent, target.name)?;
    let dir_names = names_under(&root.path, dir)?;
    let to = root.open_dir(&dir_names)?;
    if source.kind == EntryKind::Dir && within(&to, source.id, &root)? {
        return Err(invalid(tr!("project-io-copy-into-itself").to_string()));
    }
    reach(Point::Pasting)?;
    let (name, id) = copy_first_free(&target, source.kind, &to, 0)?;
    let mut copy = root.path.clone();
    copy.extend(&dir_names);
    let id = entry_with(&to, &name, id);
    copy.push(name);
    Ok(Placed { path: copy, id })
}

/// Copies `target`, of `kind`, into folder `to` under the first free name
/// of [`paste_name_n`]'s from the `first`th on, and returns that name and
/// what the copy is: an entry the copy made, never one put in its place.
fn copy_first_free(
    target: &Target<'_>,
    kind: EntryKind,
    to: &File,
    first: u32,
) -> io::Result<(OsString, Identity)> {
    for n in first..10_000 {
        let name = paste_name_n(target.name, kind == EntryKind::Dir, n);
        let mut copying = Copying::default();
        match copy_new(
            &target.parent,
            target.name,
            kind,
            to,
            &name,
            true,
            &mut copying,
        )? {
            Copied::Done | Copied::Skipped => {}
            Copied::Taken => continue,
        }
        reach(Point::Copied)?;
        if let Err(err) = set_modes(to, &name, &copying) {
            discard(to, &name, &copying.owned);
            return Err(err);
        }
        let id = listing::stat_at(to, &name)?.id;
        if !copying.owned.contains(&id) {
            return Err(replaced());
        }
        return Ok((name, id));
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        tr!("project-io-no-copy-name").to_string(),
    ))
}

/// Whether folder `dir` is the folder `entry` is, or inside it: by what
/// each folder is, from `dir` up through `..` until the root's or the top
/// of the file system.
fn within(dir: &File, entry: Identity, root: &Root) -> io::Result<bool> {
    let top = listing::identity(&root.dir)?;
    let mut at = dir.try_clone()?;
    loop {
        let id = listing::identity(&at)?;
        if id == entry {
            return Ok(true);
        }
        if id == top {
            return Ok(false);
        }
        let up = open_subdir(&at, OsStr::new(".."))?;
        if listing::identity(&up)? == id {
            return Ok(false);
        }
        at = up;
    }
}

/// The name a paste of the entry at `path` into folder `dir` would take
/// there now: its own, or should that be taken, the first free one of its
/// copies' names, as [`copy_into`] picks it. It's only looked up, so it may
/// be taken by the time it's used: [`move_into`] then fails rather than
/// replace what's there. A paste into the folder the entry is in names a
/// copy.
pub fn paste_name(root: &Path, path: &Path, dir: &Path) -> io::Result<OsString> {
    paste_name_besides(root, path, dir, &[])
}

/// [`paste_name`], passing over the names in `planned` too: those taken by
/// pastes of the same batch that aren't made yet. They're compared ignoring
/// case, as the file systems macOS and Windows use by default do, so two
/// entries whose names differ only in case don't plan one path.
pub fn paste_name_besides(
    root: &Path,
    path: &Path,
    dir: &Path,
    planned: &[OsString],
) -> io::Result<OsString> {
    let root = Root::open(root)?;
    let target = root.resolve(path)?;
    let kind = listing::stat_at(&target.parent, target.name)?.kind;
    let dir = root.open_dir(&names_under(&root.path, dir)?)?;
    let folded = |name: &OsStr| name.to_string_lossy().to_lowercase();
    let planned: Vec<String> = planned.iter().map(|name| folded(name)).collect();
    for n in 0..10_000 {
        let name = paste_name_n(target.name, kind == EntryKind::Dir, n);
        if planned.contains(&folded(&name)) {
            continue;
        }
        match listing::stat_at(&dir, &name) {
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(name),
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        tr!("project-io-no-copy-name").to_string(),
    ))
}

/// Moves the entry at `from` into folder `dir`, named `name` there (a
/// single component, as [`paste_name`] gives; it needn't be UTF-8), as a
/// paste of a cut entry does, and returns its new path. Moving it to where
/// it is does nothing.
///
/// An entry already at the new path fails with
/// [`io::ErrorKind::AlreadyExists`], checked atomically with the move:
/// nothing is ever replaced. A folder can't move into itself or a folder in
/// it ([`io::ErrorKind::InvalidInput`]), checked by what the folders are, as
/// [`copy_into`] checks; should the folders be moved meanwhile, the system
/// refuses that move too. An entry can't move to another file system. The
/// entry and the folder are both found through the root's handles, and the
/// move is made between them.
pub fn move_into(
    root: &Path,
    from: &Path,
    dir: &Path,
    name: impl AsRef<OsStr>,
) -> io::Result<PathBuf> {
    let name = name.as_ref();
    validate_os_component(name)?;
    let root = Root::open(root)?;
    let target = root.resolve(from)?;
    let source = listing::stat_at(&target.parent, target.name)?;
    let dir_names = names_under(&root.path, dir)?;
    let to_dir = root.open_dir(&dir_names)?;
    if source.kind == EntryKind::Dir && within(&to_dir, source.id, &root)? {
        return Err(invalid(tr!("project-io-move-into-itself").to_string()));
    }
    let mut to = root.path.clone();
    to.extend(&dir_names);
    to.push(name);
    let same_folder = listing::identity(&to_dir)? == listing::identity(&target.parent)?;
    if same_folder && name == target.name {
        return Ok(to);
    }
    reach(Point::Pasting)?;
    if let Err(err) = rename_noreplace(&target.parent, target.name, &to_dir, name) {
        // The system's refusal of a folder moved inside itself since.
        if source.kind == EntryKind::Dir && within(&to_dir, source.id, &root).unwrap_or(false) {
            return Err(invalid(tr!("project-io-move-into-itself").to_string()));
        }
        return Err(err);
    }
    Ok(to)
}

/// Whether there's an entry at `path` under the root, a symlink counting
/// as one. It's looked for through the root's handles: a symlinked folder
/// on the way fails with [`io::ErrorKind::InvalidInput`] rather than being
/// followed, and a folder on the way that's missing, or that's a file,
/// means there's none.
pub fn exists(root: &Path, path: &Path) -> io::Result<bool> {
    let root = Root::open(root)?;
    let found = (root.resolve(path))
        .and_then(|target| listing::stat_at(&target.parent, target.name).map(drop));
    match found {
        Ok(()) => Ok(true),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

/// [`validate_component`] for a name that may not be UTF-8: one that isn't
/// is refused only for a `/` or a NUL in it, or for being empty.
fn validate_os_component(name: &OsStr) -> Result<(), NameError> {
    if let Some(name) = name.to_str() {
        return validate_component(name);
    }
    let bytes = name.as_encoded_bytes();
    if bytes.contains(&0) {
        return Err(NameError::Nul);
    }
    if bytes.iter().any(|&b| is_separator(char::from(b))) {
        return Err(NameError::Separator);
    }
    Ok(())
}

/// The `n`th name a pasted entry tries: its own, then its copies'
/// ([`copy_name`]).
fn paste_name_n(name: &OsStr, folder: bool, n: u32) -> OsString {
    if n == 0 {
        name.to_owned()
    } else {
        copy_name(name, folder, n)
    }
}

/// The longest name, in bytes, on the file systems served (`NAME_MAX`).
const NAME_MAX: usize = 255;

/// The Finder's name for copy `n` of `name`: `name copy.ext`, then
/// `name copy 2.ext`, …, with a folder's name not split at a dot. A name
/// that is already a copy's loses its ` copy` or ` copy N` first. The stem is
/// cut short (at a character boundary, where it is UTF-8) to keep the name
/// within [`NAME_MAX`] bytes. The extension is kept whenever a non-empty
/// stem, the suffix, the dot and the extension fit; only when they can't is
/// it kept as part of the stem instead.
fn copy_name(name: &OsStr, folder: bool, n: u32) -> OsString {
    let path = Path::new(name);
    let mut suffix = b" copy".to_vec();
    if n > 1 {
        suffix.extend_from_slice(format!(" {n}").as_bytes());
    }
    let split = match (folder, path.file_stem(), path.extension()) {
        (false, Some(stem), Some(ext)) => {
            let stem = strip_copy_suffix(stem.as_encoded_bytes());
            // What is left for the stem beside the suffix, the dot and the
            // extension, if anything.
            NAME_MAX
                .checked_sub(suffix.len() + 1 + ext.len())
                .map(|room| (cut(stem, room), ext.as_encoded_bytes()))
                .filter(|(stem, _)| !stem.is_empty())
        }
        _ => None,
    };
    let (stem, ext) = match split {
        Some((stem, ext)) => (stem, Some(ext)),
        None => (
            cut(
                strip_copy_suffix(name.as_encoded_bytes()),
                NAME_MAX - suffix.len(),
            ),
            None,
        ),
    };
    let mut copy = stem.to_vec();
    copy.extend_from_slice(&suffix);
    if let Some(ext) = ext {
        copy.push(b'.');
        copy.extend_from_slice(ext);
    }
    os_string_from_bytes(copy)
}

/// A name from the bytes [`copy_name`] built.
#[cfg(unix)]
fn os_string_from_bytes(bytes: Vec<u8>) -> OsString {
    OsString::from_vec(bytes)
}

/// A name from the bytes [`copy_name`] built from a name's encoded bytes,
/// cut where they are UTF-8 at a character boundary. A name that isn't
/// UTF-8 (one with an unpaired surrogate) may be cut inside its encoding,
/// so it is read lossily.
#[cfg(windows)]
fn os_string_from_bytes(bytes: Vec<u8>) -> OsString {
    match String::from_utf8(bytes) {
        Ok(name) => name.into(),
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned().into(),
    }
}

/// `bytes` cut to at most `max`, at a character boundary where they are
/// UTF-8.
fn cut(bytes: &[u8], max: usize) -> &[u8] {
    if bytes.len() <= max {
        return bytes;
    }
    let mut end = max;
    if let Ok(text) = std::str::from_utf8(bytes) {
        while !text.is_char_boundary(end) {
            end -= 1;
        }
    }
    &bytes[..end]
}

/// `stem` without a trailing ` copy` or ` copy N`, unless that is all of it.
fn strip_copy_suffix(stem: &[u8]) -> &[u8] {
    let digits = stem.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    let base = if digits > 0 {
        match stem[..stem.len() - digits].strip_suffix(b" copy ") {
            Some(base) => base,
            None => return stem,
        }
    } else {
        match stem.strip_suffix(b" copy") {
            Some(base) => base,
            None => return stem,
        }
    };
    if base.is_empty() { stem } else { base }
}

/// What [`copy_new`] did.
enum Copied {
    Done,
    /// The destination name was taken; nothing was made.
    Taken,
    /// Neither a file, a folder nor a symlink, so left out.
    Skipped,
}

/// What a copy has made: everything, to remove should it fail, and its
/// folders, to give them their permissions once it is complete.
#[derive(Default)]
struct Copying {
    /// Where the copy has got to, below its top.
    path: Vec<OsString>,
    /// Each folder below the copy's top (the top itself is the empty path),
    /// after the folders in it, with what it is and its permissions.
    folders: Vec<(Vec<OsString>, Identity, u32)>,
    /// Every entry made.
    owned: Owned,
    /// The copy's top folder, held open: the one descriptor a copy keeps, so
    /// its folders are found from the folder copied, and so its identity
    /// can't pass to another.
    top: Option<File>,
}

/// The entries an operation made, which are all that undoing it removes.
type Owned = HashSet<Identity>;

/// Gives the folders of complete copy `name` in `dir` the permissions
/// [`copy_new`] recorded, which may not let their owner write or even search
/// them, now that everything is in them. Each folder is opened afresh from
/// the copy's top (so as few are open at once as the copy is deep), inner
/// ones first, and checked to be the one copied before its permissions
/// change: one swapped in for it is left as it is and fails the copy, as does
/// `name` no longer leading to the copy.
fn set_modes(dir: &File, name: &OsStr, copying: &Copying) -> io::Result<()> {
    let Some(top) = &copying.top else {
        return Ok(());
    };
    let replaced = || {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            tr!("project-io-copy-folder-replaced").to_string(),
        )
    };
    for (path, id, mode) in &copying.folders {
        let mut folder = top.try_clone()?;
        for component in path {
            folder = open_dir_at(&folder, component, Access::Read)?;
        }
        if listing::identity(&folder)? != *id {
            return Err(replaced());
        }
        set_mode(&folder, *mode)?;
    }
    if listing::stat_at(dir, name)?.id != listing::identity(top)? {
        return Err(replaced());
    }
    Ok(())
}

/// Copies entry `name` of `kind` in `from` to new entry `to_name` in `to`.
/// At the `top`, something not to be copied is an error rather than
/// [`Copied::Skipped`]. Everything made is added to `copying`, and each
/// folder made is left writable by its owner and added with the permissions
/// it is to have. Should it fail, what it made is removed again.
fn copy_new(
    from: &File,
    name: &OsStr,
    kind: EntryKind,
    to: &File,
    to_name: &OsStr,
    top: bool,
    copying: &mut Copying,
) -> io::Result<Copied> {
    let skip = || {
        if top {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                tr!("project-io-duplicate-kind").to_string(),
            ));
        }
        log::warn!("duplicate: left out {name:?}, neither a file, folder nor symlink");
        Ok(Copied::Skipped)
    };
    let made = |result: io::Result<()>| match result {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(err),
    };
    match kind {
        EntryKind::Symlink => {
            let link = read_link_at(from, name)?;
            if !made(symlink_at(&link, to, to_name))? {
                return Ok(Copied::Taken);
            }
            reach(Point::Recording)?;
            // The copy's, to record and to remove should the copy fail, once
            // a handle on the link itself agrees. Until then it's never
            // removed: a file in its place unlinked would be lost.
            let id = listing::stat_at(to, to_name)?.id;
            check_made_link(to, to_name, &link, id)?;
            copying.owned.insert(id);
        }
        EntryKind::File => {
            // A FIFO, socket or device counts as a file in a listing. Look
            // before opening: a socket can't be opened at all.
            if !is_regular_at(from, name)? {
                return skip();
            }
            let mut source = open_for_reading(from, name)?;
            let metadata = source.metadata()?;
            // Swapped since it was looked at.
            if !metadata.is_file() {
                return skip();
            }
            let mut copy = match create_new_file(to, to_name, 0o600) {
                Ok(copy) => copy,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    return Ok(Copied::Taken);
                }
                Err(err) => return Err(err),
            };
            let result = (|| {
                copying.owned.insert(listing::identity(&copy)?);
                io::copy(&mut source, &mut copy)?;
                copy_xattrs(&source, &copy, name);
                set_mode(&copy, mode_of(&metadata))?;
                copy.set_modified(metadata.modified()?)
            })();
            if result.is_err() {
                discard(to, to_name, &copying.owned);
            }
            result?;
        }
        EntryKind::Dir => {
            if !made(mkdir_at(to, to_name, 0o700))? {
                return Ok(Copied::Taken);
            }
            // What it is, once it is opened.
            let result = (|| {
                reach(Point::Recording)?;
                // What it is, by name, to confirm. One that can't be looked
                // up is not known to be ours, and is kept.
                let id = made_dir_id(to, to_name)?;
                // Open to its owner until it is filled, whatever the source's
                // mode, and whatever the umask took from `mkdirat`'s: once
                // the handle says it's the folder made. Until then it's
                // neither recorded nor removed as the copy's.
                let copy = reach(Point::Opening)
                    .and_then(|()| own_made_dir(to, to_name, id))
                    .inspect_err(|err| {
                        if err.kind() != io::ErrorKind::AlreadyExists {
                            drop_unconfirmed_dir(to, to_name, id);
                        }
                    })?;
                copying.owned.insert(id);
                reach(Point::Made)?;
                let source = open_dir_at(from, name, Access::Read)?;
                copy_xattrs(&source, &copy, name);
                let mode = mode_of(&source.metadata()?);
                let mut children = listing::read_dir(&source)?;
                children.sort_by(|(a, _), (b, _)| a.cmp(b));
                for (child, kind) in children {
                    let kind = match kind {
                        Some(kind) => kind,
                        None => listing::stat_at(&source, &child)?.kind,
                    };
                    // A folder this copy made, there now: a paste's target
                    // folder moved into what it copies. Never copied, so
                    // the copy can't copy itself.
                    let made = || {
                        listing::stat_at(&source, &child)
                            .is_ok_and(|stat| copying.owned.contains(&stat.id))
                    };
                    if kind == EntryKind::Dir && made() {
                        continue;
                    }
                    copying.path.push(child.clone());
                    let copied = copy_new(&source, &child, kind, &copy, &child, false, copying);
                    copying.path.pop();
                    if let Copied::Taken = copied? {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            tr!("project-io-entry-in-new-copy").to_string(),
                        ));
                    }
                }
                copying.folders.push((copying.path.clone(), id, mode));
                if top {
                    copying.top = Some(copy);
                }
                Ok(())
            })();
            if result.is_err() {
                discard(to, to_name, &copying.owned);
            }
            result?;
        }
    }
    Ok(Copied::Done)
}

/// Copies the extended attributes of `source` to `copy`, through the handles
/// alone. A failure is logged, naming the entry: the copy is kept.
#[cfg(target_os = "macos")]
fn copy_xattrs(source: &File, copy: &File, name: &OsStr) {
    // SAFETY: both are open descriptors; no state is passed.
    let status = unsafe {
        libc::fcopyfile(
            source.as_raw_fd(),
            copy.as_raw_fd(),
            std::ptr::null_mut(),
            libc::COPYFILE_XATTR,
        )
    };
    if status != 0 {
        let err = io::Error::last_os_error();
        log::warn!("duplicate: extended attributes of {name:?} not copied: {err}");
    }
}

#[cfg(not(target_os = "macos"))]
fn copy_xattrs(_source: &File, _copy: &File, _name: &OsStr) {}

/// Removes entry `name` in `dir` should it be one of `owned`, with, for a
/// folder, whatever in it is: anything else, there or put in its place, is
/// kept, and so is a folder that keeps it. Each entry is renamed to a name
/// of its own before it is checked, so what is checked is what is removed.
/// A folder is made writable by its owner first, whatever permissions it was
/// given, through the handle checked to be it. Where the platform refuses to
/// rename it (`PermissionDenied`: a folder its owner can't write, on some
/// macOS versions) it is checked and removed where it is, a folder only
/// should it be empty; any other rename error removes nothing. As far as it
/// can: it fails silently.
fn discard(dir: &File, name: &OsStr, owned: &Owned) {
    if !listing::stat_at(dir, name).is_ok_and(|stat| owned.contains(&stat.id)) {
        return;
    }
    // Where the file system can't rename without replacing, or the platform
    // refuses to rename the entry, checked where it is.
    let staged = match rename_to_temp(dir, name, "discard") {
        Ok(staged) => staged,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
            ) =>
        {
            name.to_owned()
        }
        Err(_) => return,
    };
    let restore = || {
        if staged != name
            && let Err(err) = rename_noreplace(dir, &staged, dir, name)
        {
            log::warn!("left {name:?} as {staged:?} after a failed operation: {err}");
        }
    };
    let Ok(stat) = listing::stat_at(dir, &staged) else {
        return;
    };
    if !owned.contains(&stat.id) {
        return restore();
    }
    let _ = reach(Point::Discarding);
    let is_dir = stat.kind == EntryKind::Dir;
    if is_dir {
        match own_dir(dir, &staged, Some(stat.id)) {
            Ok(sub) => {
                for (child, _) in listing::read_dir(&sub).unwrap_or_default() {
                    discard(&sub, &child, owned);
                }
            }
            // Another folder in its place is kept as it is.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return restore(),
            // One that can't be opened (where its owner can't read it and
            // nothing opens it without access) is removed only should it be
            // empty.
            Err(_) => {}
        }
    }
    if remove_at(dir, &staged, is_dir).is_err() {
        restore();
    }
}

/// `path` relative to `root`, its components joined with `/`. A relative
/// `path` is taken as relative to the root already; an absolute one outside
/// the root is returned whole. The root itself is the empty string.
pub fn relative_path(root: &Path, path: &Path) -> String {
    let rel = match path.strip_prefix(root) {
        Ok(rel) => rel,
        Err(_) if path.is_relative() => path,
        Err(_) => return path.to_string_lossy().into_owned(),
    };
    let names: Vec<_> = rel
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy()),
            Component::ParentDir => Some("..".into()),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => None,
        })
        .collect();
    names.join("/")
}

/// The project root, opened.
struct Root {
    /// Absolute, as given.
    path: PathBuf,
    dir: File,
}

/// An entry under the root: its folder, opened, and its name.
struct Target<'p> {
    parent: File,
    name: &'p OsStr,
    /// Absolute.
    path: PathBuf,
}

impl Root {
    fn open(root: &Path) -> io::Result<Self> {
        let path = std::path::absolute(root)?;
        let dir = match listing::open_dirs(&path, Access::Search) {
            Ok(mut dirs) => dirs.pop().expect("`/` is always opened"),
            Err(unreached) => return Err(unreached.err),
        };
        Ok(Self { path, dir })
    }

    /// Opens the folder `names` lead to from the root.
    fn open_dir(&self, names: &[&OsStr]) -> io::Result<File> {
        let mut dir = self.dir.try_clone()?;
        for name in names {
            dir = open_subdir(&dir, name)?;
        }
        Ok(dir)
    }

    /// The entry at `path`, which must be below the root, not the root.
    fn resolve<'p>(&self, path: &'p Path) -> io::Result<Target<'p>> {
        let names = names_under(&self.path, path)?;
        let Some((name, above)) = names.split_last() else {
            return Err(invalid(tr!("project-io-project-root-itself").to_string()));
        };
        let mut full = self.path.clone();
        full.extend(&names);
        Ok(Target {
            parent: self.open_dir(above)?,
            name,
            path: full,
        })
    }
}

/// The names of `path` below `root`: `path` is absolute under `root` or
/// relative to it, and has no `..`.
fn names_under<'p>(root: &Path, path: &'p Path) -> io::Result<Vec<&'p OsStr>> {
    let rel = if path.is_absolute() {
        path.strip_prefix(root)
            .map_err(|_| invalid(tr!("project-io-path-outside-root").to_string()))?
    } else {
        path
    };
    rel.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(Ok(name)),
            Component::CurDir => None,
            Component::ParentDir => Some(Err(invalid(
                tr!("project-io-dotdot-in-root-path").to_string(),
            ))),
            Component::RootDir | Component::Prefix(_) => Some(Err(invalid(
                tr!("project-io-path-outside-root").to_string(),
            ))),
        })
        .collect()
}

fn invalid(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

/// Opens folder `name` in `dir` for search, refusing a symlink.
fn open_subdir(dir: &File, name: &OsStr) -> io::Result<File> {
    open_dir_at(dir, name, Access::Search)
}

/// Opens folder `name` in `dir` without following a symlink. A symlink there
/// fails with [`io::ErrorKind::InvalidInput`], as it could lead out of the
/// root, and a file with [`io::ErrorKind::NotADirectory`].
fn open_dir_at(dir: &File, name: &OsStr, access: Access) -> io::Result<File> {
    listing::open_at(dir, name, access).map_err(|err| {
        // A symlink opened as a folder without following it fails as not a
        // folder (or, on some systems, as a loop), like a file does.
        let not_dir = listing::is_not_dir_error(&err) || listing::is_symlink_error(&err);
        match listing::stat_at(dir, name) {
            Ok(stat) if not_dir && stat.kind == EntryKind::Symlink => {
                invalid(tr!("project-io-symlinked-folder-outside-root").to_string())
            }
            Ok(stat) if not_dir && stat.kind == EntryKind::File => io::Error::new(
                io::ErrorKind::NotADirectory,
                tr!("project-io-file-for-folder").to_string(),
            ),
            _ => err,
        }
    })
}

/// Creates file `name` in `dir`, failing if anything is there (a symlink
/// included, which is never followed), and opens it for writing. `mode` is
/// its permissions, less the umask, on Unix.
#[cfg(unix)]
fn create_new_file(dir: &File, name: &OsStr, mode: libc::mode_t) -> io::Result<File> {
    let flags = libc::O_WRONLY
        | libc::O_CREAT
        | libc::O_EXCL
        | libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC;
    open_in(dir, name, flags, mode)
}

/// Opens file `name` in `dir` for writing, as it is: not through a symlink
/// (which fails as [`listing::is_symlink_error`] tells), and without waiting
/// on a FIFO.
#[cfg(unix)]
fn open_for_writing(dir: &File, name: &OsStr) -> io::Result<File> {
    // Not `O_TRUNC`, which would empty something else found there before it
    // is checked; non-blocking, so a FIFO doesn't wait for a reader.
    let flags =
        libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;
    open_in(dir, name, flags, 0)
}

/// Opens file `name` in `dir` for reading, not through a symlink, and
/// without waiting on a FIFO.
#[cfg(unix)]
fn open_for_reading(dir: &File, name: &OsStr) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
    open_in(dir, name, flags, 0)
}

/// Whether entry `name` in `dir` is a regular file, not following a symlink:
/// not a FIFO, socket or device, which count as files in a listing.
#[cfg(unix)]
fn is_regular_at(dir: &File, name: &OsStr) -> io::Result<bool> {
    Ok(mode_at(dir, name)? & libc::S_IFMT == libc::S_IFREG)
}

/// Removes entry `name` from `dir`: an empty folder if `is_dir`, else a
/// file or a symlink.
#[cfg(unix)]
fn remove_at(dir: &File, name: &OsStr, is_dir: bool) -> io::Result<()> {
    unlink_at(dir, name, if is_dir { libc::AT_REMOVEDIR } else { 0 })
}

/// The permission bits of `metadata`.
#[cfg(unix)]
fn mode_of(metadata: &std::fs::Metadata) -> u32 {
    metadata.mode() & 0o777
}

/// Gives open `file` the permission bits `mode`.
#[cfg(unix)]
fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    file.set_permissions(Permissions::from_mode(mode))
}

#[cfg(windows)]
fn create_new_file(dir: &File, name: &OsStr, _mode: u32) -> io::Result<File> {
    crate::win::open_in(dir, name, crate::win::Open::CreateNew)
}

#[cfg(windows)]
fn open_for_writing(dir: &File, name: &OsStr) -> io::Result<File> {
    crate::win::open_in(dir, name, crate::win::Open::Write)
}

#[cfg(windows)]
fn open_for_reading(dir: &File, name: &OsStr) -> io::Result<File> {
    crate::win::open_in(dir, name, crate::win::Open::Read)
}

/// Windows has no FIFOs, sockets or devices in a folder: a file is regular.
#[cfg(windows)]
fn is_regular_at(dir: &File, name: &OsStr) -> io::Result<bool> {
    Ok(listing::stat_at(dir, name)?.kind == EntryKind::File)
}

#[cfg(windows)]
fn remove_at(dir: &File, name: &OsStr, is_dir: bool) -> io::Result<()> {
    crate::win::remove_at(dir, name, is_dir)
}

#[cfg(windows)]
fn mkdir_at(dir: &File, name: &OsStr, _mode: u32) -> io::Result<()> {
    crate::win::mkdir_at(dir, name)
}

#[cfg(windows)]
fn rename_noreplace(from_dir: &File, from: &OsStr, to_dir: &File, to: &OsStr) -> io::Result<()> {
    crate::win::rename_noreplace(from_dir, from, to_dir, to)
}

/// Copying a symlink isn't supported on Windows, where making one takes a
/// privilege (or Developer Mode) most users don't have.
#[cfg(windows)]
fn symlink_at(_target: &OsStr, _dir: &File, _name: &OsStr) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        tr!("project-io-symlink-copy-windows").to_string(),
    ))
}

#[cfg(windows)]
fn read_link_at(_dir: &File, _name: &OsStr) -> io::Result<OsString> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        tr!("project-io-symlink-copy-windows").to_string(),
    ))
}

/// Windows' only permission bit is a file's read-only attribute: `0o555`
/// for a read-only file, else `0o777`.
#[cfg(windows)]
fn mode_of(metadata: &std::fs::Metadata) -> u32 {
    if metadata.permissions().readonly() {
        0o555
    } else {
        0o777
    }
}

/// Makes open `file` read-only when `mode` lets no one write it. A folder's
/// read-only attribute means something else to Windows (that it is
/// customized), so folders are left as they are.
#[cfg(windows)]
fn set_mode(file: &File, mode: u32) -> io::Result<()> {
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        return Ok(());
    }
    let mut permissions = metadata.permissions();
    permissions.set_readonly(mode & 0o222 == 0);
    file.set_permissions(permissions)
}

#[cfg(unix)]
fn c_name(name: &OsStr) -> io::Result<CString> {
    Ok(CString::new(name.as_bytes())?)
}

/// The mode of entry `name` in `dir`, not following a symlink.
#[cfg(unix)]
fn mode_at(dir: &File, name: &OsStr) -> io::Result<libc::mode_t> {
    let name = c_name(name)?;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `dir` is an open descriptor, `name` is NUL-terminated and
    // `stat` is valid for writes of a `libc::stat`.
    check(unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    // SAFETY: `fstatat` succeeded, so it filled `stat`.
    Ok(unsafe { stat.assume_init() }.st_mode)
}

#[cfg(unix)]
fn check(result: c_int) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Opens `name` in `dir` with `flags`, and `mode` should it create it.
#[cfg(unix)]
fn open_in(dir: &File, name: &OsStr, flags: c_int, mode: libc::mode_t) -> io::Result<File> {
    let name = c_name(name)?;
    // SAFETY: `dir` is an open descriptor and `name` is NUL-terminated.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags,
            libc::c_uint::from(mode),
        )
    };
    check(fd)?;
    // SAFETY: `openat` returned a new descriptor that nothing else owns.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

#[cfg(unix)]
fn mkdir_at(dir: &File, name: &OsStr, mode: libc::mode_t) -> io::Result<()> {
    let name = c_name(name)?;
    // SAFETY: `dir` is an open descriptor and `name` is NUL-terminated.
    check(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), mode) })
}

/// Opens folder `name` in `dir` for reading without following a symlink,
/// checked to be `expected` where one is given, and gives its owner all
/// access to it through the handle checked, whatever its permissions were:
/// never by name. Another folder found fails with
/// [`io::ErrorKind::AlreadyExists`], its permissions as they were.
fn own_dir(dir: &File, name: &OsStr, expected: Option<Identity>) -> io::Result<File> {
    let folder = match open_dir_at(dir, name, Access::Read) {
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            return own_closed_dir(dir, name, expected);
        }
        result => result?,
    };
    if expected.is_some_and(|id| listing::identity(&folder).ok() != Some(id)) {
        return Err(replaced());
    }
    set_mode(&folder, 0o700)?;
    Ok(folder)
}

/// Opens folder `name` in `dir`, which this operation just made and found
/// by name to be `id`, and checks the handle is what was made: `id`, and
/// still empty (nothing has been put in it yet). One that isn't fails with
/// [`io::ErrorKind::AlreadyExists`], and is not to be counted as made.
///
/// This narrows, but can't close, the instant between `mkdir` and the
/// lookup by name: no call makes a folder and opens it at once. Another
/// process of the same user that swaps a folder in then is taken for this
/// one only should its folder be as new as this one's: empty.
fn open_made_dir(dir: &File, name: &OsStr, id: Identity) -> io::Result<File> {
    // One its owner can't read (a umask that takes that, or another's in its
    // place) can't be told empty: it fails as it is.
    let folder = open_dir_at(dir, name, Access::Read)?;
    check_made_dir(&folder, id)?;
    Ok(folder)
}

/// Confirms folder `name` that `dir` just made, as [`open_made_dir`] does,
/// and returns what it is and its handle. Should that fail, it's never
/// recorded or used; one that isn't the folder made, or isn't known not to
/// be, is left as it is ([`drop_unconfirmed_dir`]).
fn confirm_made_dir(dir: &File, name: &OsStr) -> io::Result<(Identity, File)> {
    let id = made_dir_id(dir, name)?;
    reach(Point::Opening)
        .and_then(|()| open_made_dir(dir, name, id))
        .map(|folder| (id, folder))
        .inspect_err(|err| {
            if err.kind() != io::ErrorKind::AlreadyExists {
                drop_unconfirmed_dir(dir, name, id);
            }
        })
}

/// What folder `name` that `dir` just made is, looked up by name: anything
/// but a folder there now isn't the one made, and fails with
/// [`io::ErrorKind::AlreadyExists`].
fn made_dir_id(dir: &File, name: &OsStr) -> io::Result<Identity> {
    let stat = listing::stat_at(dir, name)?;
    if stat.kind != EntryKind::Dir {
        return Err(replaced());
    }
    Ok(stat.id)
}

/// Removes folder `name` in `dir`, made by this operation and looked up by
/// name to be `id`, whose confirmation failed for want of a resource or of
/// access: should it still be that folder, and only should it be empty
/// (`rmdir` removes nothing else). Nothing in it is removed, and its
/// permissions never change. As far as it can: it fails silently.
fn drop_unconfirmed_dir(dir: &File, name: &OsStr, id: Identity) {
    let ours = |stat: listing::Stat| stat.kind == EntryKind::Dir && stat.id == id;
    if listing::stat_at(dir, name).is_ok_and(ours) {
        let _ = remove_at(dir, name, true);
    }
}

/// Whether open `folder` is the folder just made, `id`, and still empty:
/// [`io::ErrorKind::AlreadyExists`] if not.
fn check_made_dir(folder: &File, id: Identity) -> io::Result<()> {
    if listing::identity(folder)? != id || !listing::read_dir(folder)?.is_empty() {
        return Err(replaced());
    }
    Ok(())
}

/// [`own_dir`] for folder `name` that a copy just made and found by name to
/// be `id`: checked through the handle to be what was made, as
/// [`open_made_dir`] checks it, before its permissions change. One that
/// isn't fails with [`io::ErrorKind::AlreadyExists`], its permissions as
/// they were (but for a folder its owner can't read, which Linux has to
/// open for reading first).
fn own_made_dir(dir: &File, name: &OsStr, id: Identity) -> io::Result<File> {
    match open_dir_at(dir, name, Access::Read) {
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            let folder = own_closed_dir(dir, name, Some(id))?;
            check_made_dir(&folder, id)?;
            Ok(folder)
        }
        result => {
            let folder = result?;
            check_made_dir(&folder, id)?;
            set_mode(&folder, 0o700)?;
            Ok(folder)
        }
    }
}

/// Whether symlink `name` in `dir`, which a copy just made pointing to
/// `link` and found by name to be `id`, is what was made: a handle on the
/// link itself (where the platform opens one) is `id`, a symlink with no
/// other name, and the name still leads to it, pointing to `link`. One that
/// isn't fails with [`io::ErrorKind::AlreadyExists`], and is not the copy's.
///
/// As [`open_made_dir`] for a folder, this narrows the instant between
/// `symlink` and the lookup by name without closing it: a link another
/// process of the same user swaps in then is taken for the copy's only
/// should it be a new link to the same place.
fn check_made_link(dir: &File, name: &OsStr, link: &OsStr, id: Identity) -> io::Result<()> {
    let made = made_link_is(dir, name, id)?
        && read_link_at(dir, name)? == link
        && listing::stat_at(dir, name)?.id == id;
    if !made {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            tr!("project-io-path-no-longer-leads").to_string(),
        ));
    }
    Ok(())
}

/// Whether a handle opened on symlink `name` in `dir` itself, never
/// following it, is `id`, a symlink, with one name.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn made_link_is(dir: &File, name: &OsStr, id: Identity) -> io::Result<bool> {
    #[cfg(target_os = "linux")]
    let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // Never blocking on a FIFO in its place.
    #[cfg(target_vendor = "apple")]
    let flags = libc::O_RDONLY | libc::O_SYMLINK | libc::O_NONBLOCK | libc::O_CLOEXEC;
    let metadata = open_in(dir, name, flags, 0)?.metadata()?;
    Ok(metadata.file_type().is_symlink()
        && (metadata.dev(), metadata.ino()) == id
        && metadata.nlink() == 1)
}

/// Nothing here opens a symlink itself: it's checked by name alone.
#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn made_link_is(_: &File, _: &OsStr, _: Identity) -> io::Result<bool> {
    Ok(true)
}

fn replaced() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        tr!("project-io-folder-replaced").to_string(),
    )
}

/// [`own_dir`] for a folder its owner can't read: opened as a path alone,
/// which takes no access, checked, given its owner's access through that
/// descriptor's `/proc/self/fd` link, and opened for reading through it.
#[cfg(target_os = "linux")]
fn own_closed_dir(dir: &File, name: &OsStr, expected: Option<Identity>) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let path = open_in(dir, name, flags, 0)?;
    let id = listing::identity(&path)?;
    if expected.is_some_and(|expected| expected != id) {
        return Err(replaced());
    }
    reach(Point::Owning)?;
    let link = PathBuf::from(format!("/proc/self/fd/{}", path.as_raw_fd()));
    std::fs::set_permissions(&link, Permissions::from_mode(0o700))?;
    let folder = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(&link)?;
    if listing::identity(&folder)? != id {
        return Err(replaced());
    }
    Ok(folder)
}

/// [`own_dir`] for a folder its owner can't read. Nothing here opens one
/// without access, and its permissions are never changed by name, so it is
/// left as it is: [`io::ErrorKind::PermissionDenied`].
#[cfg(not(target_os = "linux"))]
fn own_closed_dir(_: &File, _: &OsStr, _: Option<Identity>) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        tr!("project-io-folder-unreadable").to_string(),
    ))
}

#[cfg(unix)]
fn unlink_at(dir: &File, name: &OsStr, flags: c_int) -> io::Result<()> {
    let name = c_name(name)?;
    // SAFETY: `dir` is an open descriptor and `name` is NUL-terminated.
    check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) })
}

#[cfg(unix)]
fn symlink_at(target: &OsStr, dir: &File, name: &OsStr) -> io::Result<()> {
    let target = c_name(target)?;
    let name = c_name(name)?;
    // SAFETY: `dir` is an open descriptor and both names are NUL-terminated.
    check(unsafe { libc::symlinkat(target.as_ptr(), dir.as_raw_fd(), name.as_ptr()) })
}

/// What symlink `name` in `dir` points to.
#[cfg(unix)]
fn read_link_at(dir: &File, name: &OsStr) -> io::Result<OsString> {
    let name = c_name(name)?;
    let mut buffer = vec![0u8; 1024];
    loop {
        // SAFETY: `dir` is an open descriptor, `name` is NUL-terminated and
        // `buffer` is valid for writes of its length.
        let len = unsafe {
            libc::readlinkat(
                dir.as_raw_fd(),
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        let len = usize::try_from(len).map_err(|_| io::Error::last_os_error())?;
        // A full buffer may have cut the target short.
        if len < buffer.len() {
            buffer.truncate(len);
            return Ok(OsString::from_vec(buffer));
        }
        buffer.resize(buffer.len() * 2, 0);
    }
}

/// Renames `from` in `from_dir` to `to` in `to_dir`, failing with
/// [`io::ErrorKind::AlreadyExists`] if `to` exists, atomically. A file system
/// with no such rename fails it with [`io::ErrorKind::Unsupported`]: there is
/// no safe way round it, as a check then a rename could replace what appeared
/// between, and a link then an unlink could remove what replaced the source.
#[cfg(unix)]
fn rename_noreplace(from_dir: &File, from: &OsStr, to_dir: &File, to: &OsStr) -> io::Result<()> {
    no_replace_result(rename_exclusive(
        from_dir,
        &c_name(from)?,
        to_dir,
        &c_name(to)?,
    ))
}

/// What a rename that refuses to replace returned, its file system's want of
/// support made [`io::ErrorKind::Unsupported`].
#[cfg(unix)]
fn no_replace_result(result: io::Result<()>) -> io::Result<()> {
    result.map_err(|err| {
        let errno = err.raw_os_error();
        let unsupported = matches!(errno, Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP))
            || errno == Some(libc::EOPNOTSUPP);
        if unsupported {
            io::Error::new(
                io::ErrorKind::Unsupported,
                tr!("project-io-rename-may-replace").to_string(),
            )
        } else {
            err
        }
    })
}

/// The system's rename that refuses to replace.
#[cfg(target_os = "linux")]
fn rename_exclusive(from_dir: &File, from: &CStr, to_dir: &File, to: &CStr) -> io::Result<()> {
    // The system call itself, as glibc's wrapper (2.28+) makes it: the musl that Rust's static
    // `*-linux-musl` builds link (tenmoku-server) has no `renameat2` symbol.
    // SAFETY: both descriptors are open and both names are NUL-terminated.
    check(unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            from_dir.as_raw_fd(),
            from.as_ptr(),
            to_dir.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        ) as c_int
    })
}

/// The system's rename that refuses to replace.
#[cfg(target_vendor = "apple")]
fn rename_exclusive(from_dir: &File, from: &CStr, to_dir: &File, to: &CStr) -> io::Result<()> {
    // SAFETY: both descriptors are open and both names are NUL-terminated.
    check(unsafe {
        libc::renameatx_np(
            from_dir.as_raw_fd(),
            from.as_ptr(),
            to_dir.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    })
}

/// No rename that refuses to replace here.
#[cfg(all(unix, not(any(target_os = "linux", target_vendor = "apple"))))]
fn rename_exclusive(_: &File, _: &CStr, _: &File, _: &CStr) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOSYS))
}

/// A restore and a create racing another process: one that puts another
/// entry in the trashed one's place once it's checked, and one that makes
/// a folder the create's name names once it's looked for.
#[cfg(all(test, unix))]
mod undo_race_tests {
    use std::{cell::Cell, fs, io, path::PathBuf};

    use super::{
        EntryId, Point, create_recorded, entry_identity, race_tests, restore, trash_recorded,
    };

    thread_local! {
        /// Whether the next check a restore of this thread makes finds an
        /// entry born at another time than it was.
        static BORN_ELSEWHEN: Cell<bool> = const { Cell::new(false) };
    }

    /// `entry` as the restore check now being made is to find it: once
    /// after [`born_elsewhen`], with the same device and inode but another
    /// birth time, as a file re-created with a reused inode, on any file
    /// system.
    pub(super) fn as_seen(mut entry: EntryId) -> EntryId {
        if BORN_ELSEWHEN.take() {
            entry.born = Some(match entry.born {
                Some((secs, nanos)) => (secs + 1, nanos),
                None => (1, 0),
            });
        }
        entry
    }

    /// Sets [`as_seen`] for this thread's next restore check.
    fn born_elsewhen() {
        BORN_ELSEWHEN.set(true);
    }

    /// A temporary directory and its canonical path.
    fn temp() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dunce::canonicalize(dir.path()).unwrap();
        (dir, path)
    }

    #[test]
    fn a_restore_never_puts_back_what_took_the_entrys_place() {
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        let at = trashed.location().unwrap().to_owned();
        let aside = root.join("aside.txt");
        race_tests::at(Point::Restoring, {
            let (at, aside) = (at.clone(), aside.clone());
            move || {
                fs::rename(&at, &aside).unwrap();
                fs::write(&at, "another\n").unwrap();
            }
        });

        let err = restore(&root, &mut trashed).unwrap_err();

        assert!(race_tests::reached());
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!file.exists(), "nothing was put back");
        assert_eq!(fs::read_to_string(&at).unwrap(), "another\n");
        assert_eq!(fs::read_to_string(&aside).unwrap(), "trashed\n");
    }

    /// The folder `restore` stages entries in, in the Trash folder of `at`.
    fn staging(at: &std::path::Path) -> PathBuf {
        let found = fs::read_dir(at.parent().unwrap())
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".fastedit-restore-")
            });
        found.expect("a staging folder").path()
    }

    #[test]
    fn what_takes_the_staged_entrys_place_is_never_put_back() {
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        let at = trashed.location().unwrap().to_owned();
        let aside = root.join("aside.txt");
        race_tests::at(Point::Staged, {
            let (at, aside) = (at.clone(), aside.clone());
            move || {
                let staged = staging(&at).join("a.txt");
                fs::rename(&staged, &aside).unwrap();
                fs::write(&staged, "another\n").unwrap();
            }
        });

        let err = restore(&root, &mut trashed).unwrap_err();

        // No rename binds the entry it moves to one checked: what took its
        // place in that instant went, and is left alone where it landed.
        // The restore says it failed, and the record no longer claims an
        // entry in the Trash.
        assert!(race_tests::reached());
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_to_string(&file).unwrap(), "another\n");
        assert!(!trashed.in_trash().unwrap());
        assert_eq!(fs::read_to_string(&aside).unwrap(), "trashed\n");
    }

    #[test]
    fn an_entry_born_at_another_time_when_first_checked_is_not_staged() {
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        let at = trashed.location().unwrap().to_owned();
        // Never reached: the first check comes before it.
        race_tests::at(Point::Restoring, || panic!("went on to stage it"));
        born_elsewhen();

        let err = restore(&root, &mut trashed).unwrap_err();

        assert!(!BORN_ELSEWHEN.get(), "checked");
        assert!(!race_tests::reached());
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!file.exists());
        assert_eq!(trashed.location(), Some(at.as_path()));
        assert_eq!(fs::read_to_string(&at).unwrap(), "trashed\n");
    }

    #[test]
    fn a_staged_entry_born_at_another_time_goes_back_to_the_trash() {
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        let at = trashed.location().unwrap().to_owned();
        // After the first check: the next one is of the entry staged.
        race_tests::at(Point::Restoring, born_elsewhen);

        let err = restore(&root, &mut trashed).unwrap_err();

        assert!(race_tests::reached());
        assert!(!BORN_ELSEWHEN.get(), "checked");
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!file.exists(), "nothing was put back");
        assert_eq!(trashed.location(), Some(at.as_path()));
        assert_eq!(fs::read_to_string(&at).unwrap(), "trashed\n");
    }

    #[test]
    fn an_entry_published_born_at_another_time_is_not_reported_put_back() {
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        // After the staged check: the next one is of what landed.
        race_tests::at(Point::Staged, born_elsewhen);

        let err = restore(&root, &mut trashed).unwrap_err();

        assert!(race_tests::reached());
        assert!(!BORN_ELSEWHEN.get(), "checked");
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        // Left where it landed, and the record follows nothing.
        assert_eq!(fs::read_to_string(&file).unwrap(), "trashed\n");
        assert_eq!(trashed.location(), None);
        assert!(!trashed.in_trash().unwrap());
    }

    #[test]
    fn a_staged_entry_out_of_reach_stays_where_the_record_says() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        let at = trashed.location().unwrap().to_owned();
        let staging_dir = std::rc::Rc::new(std::cell::RefCell::new(None));
        race_tests::at(Point::Staged, {
            let (at, file, staging_dir) = (at.clone(), file.clone(), staging_dir.clone());
            move || {
                // Its old path taken and its Trash name with it, and the
                // staging folder can't be searched: nothing can go back.
                fs::write(&file, "taken\n").unwrap();
                fs::write(&at, "another trash\n").unwrap();
                let dir = staging(&at);
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
                *staging_dir.borrow_mut() = Some(dir);
            }
        });

        let err = restore(&root, &mut trashed).unwrap_err();

        assert!(race_tests::reached());
        // The taken path or the unsearchable folder, whichever the platform
        // checks first: macOS says the former, Linux the latter.
        let kind = err.kind();
        assert!(
            matches!(
                kind,
                io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
            ),
            "{kind:?}"
        );
        let dir = staging_dir.borrow().clone().unwrap();
        assert_eq!(trashed.location(), Some(dir.join("a.txt").as_path()));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(trashed.in_trash().unwrap());
        fs::remove_file(&file).unwrap();
        restore(&root, &mut trashed).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "trashed\n");
    }

    #[test]
    fn a_failed_restore_whose_trash_name_was_taken_keeps_where_it_is() {
        let (_dir, root) = temp();
        let file = root.join("a.txt");
        fs::write(&file, "trashed\n").unwrap();
        let mut trashed = trash_recorded(&root, &[&file]).unwrap().pop().unwrap();
        let at = trashed.location().unwrap().to_owned();
        race_tests::at(Point::Staged, {
            let (at, file) = (at.clone(), file.clone());
            move || {
                // Another trash takes its name there, and its old path is
                // taken.
                fs::write(&at, "another trash\n").unwrap();
                fs::write(&file, "taken\n").unwrap();
            }
        });

        let err = restore(&root, &mut trashed).unwrap_err();

        assert!(race_tests::reached());
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        let staged = trashed.location().unwrap().to_owned();
        assert_ne!(staged, at, "the record follows it");
        assert_eq!(fs::read_to_string(&staged).unwrap(), "trashed\n");
        assert!(trashed.in_trash().unwrap());
        fs::remove_file(&file).unwrap();
        restore(&root, &mut trashed).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "trashed\n");
        assert_eq!(fs::read_to_string(&at).unwrap(), "another trash\n");
    }

    #[test]
    fn a_folder_made_meanwhile_is_not_counted_as_made() {
        let (_dir, root) = temp();
        race_tests::at(Point::Making, {
            let theirs = root.join("a");
            move || {
                fs::create_dir(&theirs).unwrap();
                fs::write(theirs.join("theirs.txt"), "").unwrap();
            }
        });

        let created = create_recorded(&root, &root, "a/b/c.rs", false).unwrap();

        assert!(race_tests::reached());
        assert_eq!(created.path, root.join("a/b/c.rs"));
        assert_eq!(created.first.path, root.join("a/b"), "a isn't the create's");
        // What the entry is, as the workbench looks it up, birth time and all.
        let id = entry_identity(&created.first.path).unwrap();
        assert_eq!(created.first.id, id);
    }
}

/// Pastes racing another process that moves the folder pasted in into
/// the entry pasted, once it's checked.
#[cfg(test)]
mod paste_race_tests {
    use std::{
        fs, io,
        path::{Path, PathBuf},
    };

    use super::{Point, copy_into, move_into, race_tests};

    /// A temporary directory and its canonical path.
    fn temp() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dunce::canonicalize(dir.path()).unwrap();
        (dir, path)
    }

    /// Every path under `root`, relative and sorted, folders with a `/`.
    fn snapshot(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut dirs = vec![root.to_owned()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let rel = super::relative_path(root, &path);
                if path.is_dir() {
                    out.push(format!("{rel}/"));
                    dirs.push(path);
                } else {
                    out.push(rel);
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_copy_never_copies_itself_when_its_folder_moves_into_the_entry() {
        let (_dir, root) = temp();
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("a/f.txt"), "f").unwrap();
        fs::create_dir(root.join("x")).unwrap();
        let (from, to) = (root.join("x"), root.join("a/x"));
        race_tests::at(Point::Pasting, move || fs::rename(from, to).unwrap());
        copy_into(&root, &root.join("a"), &root.join("x")).unwrap();
        // The folder copied into, inside `a`, is copied once, without the
        // copy in it.
        assert_eq!(
            snapshot(&root),
            ["a/", "a/f.txt", "a/x/", "a/x/a/", "a/x/a/f.txt", "a/x/a/x/"]
        );
    }

    #[test]
    fn a_move_into_a_folder_moved_into_the_entry_is_refused() {
        let (_dir, root) = temp();
        fs::create_dir_all(root.join("a")).unwrap();
        fs::create_dir(root.join("x")).unwrap();
        let (from, to) = (root.join("x"), root.join("a/x"));
        race_tests::at(Point::Pasting, move || fs::rename(from, to).unwrap());
        let moved = move_into(&root, &root.join("a"), &root.join("x"), "a");
        assert_eq!(moved.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(snapshot(&root), ["a/", "a/x/"]);
    }
}

#[cfg(test)]
#[path = "fs_ops_race_tests.rs"]
mod race_tests;

#[cfg(test)]
#[path = "fs_ops_truncate_tests.rs"]
mod truncate_tests;

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;

    /// A link to folder `target` at `link`: on Windows a junction, which,
    /// unlike a symlink, needs no privilege, and is a link all the same.
    #[cfg(windows)]
    fn symlink(target: &Path, link: &Path) -> io::Result<()> {
        // `mklink` takes neither `\\?\` paths nor `/` separators.
        let plain = |path: &Path| {
            let text = path.to_str().unwrap();
            text.strip_prefix(r"\\?\")
                .unwrap_or(text)
                .replace('/', r"\")
        };
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &plain(link), &plain(target)])
            .stdout(std::process::Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other("mklink /J failed"))
        }
    }

    fn temp() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dunce::canonicalize(dir.path()).unwrap();
        (dir, path)
    }

    fn open(dir: &Path) -> File {
        Root::open(dir).unwrap().dir
    }

    #[test]
    #[cfg(unix)]
    fn a_file_system_without_an_exclusive_rename_is_unsupported() {
        // What `renameat2` gives where the file system lacks
        // `RENAME_NOREPLACE`: refused, never a rename that could replace.
        for errno in [libc::EINVAL, libc::ENOSYS, libc::ENOTSUP, libc::EOPNOTSUPP] {
            let err = no_replace_result(Err(io::Error::from_raw_os_error(errno))).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::Unsupported, "errno {errno}");
        }
        let err = no_replace_result(Err(io::Error::from_raw_os_error(libc::EEXIST))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        no_replace_result(Ok(())).unwrap();
    }

    #[test]
    fn a_file_created_with_contents_holds_them() {
        let (_dir, root) = temp();
        let made = create_file_with(&root, &root, "src/a.sh", b"#!/bin/sh\n").unwrap();
        assert_eq!(made, root.join("src/a.sh"));
        assert_eq!(fs::read_to_string(&made).unwrap(), "#!/bin/sh\n");
        // An existing file keeps its own, and a folder takes none.
        let err = create_file_with(&root, &root, "src/a.sh", b"x").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&made).unwrap(), "#!/bin/sh\n");
        let folder = create_file_with(&root, &root, "lib/", b"x").unwrap();
        assert!(folder.is_dir());
    }

    #[test]
    fn a_temporary_rename_name_is_bounded() {
        // A name as long as a name can be still renames through a temporary
        // one: here onto a hard link of itself, which finds it taken, and
        // then onto a free name.
        let (_dir, root) = temp();
        let long = "x".repeat(255);
        let other = "y".repeat(255);
        fs::write(root.join(&long), "x").unwrap();
        let dir = open(&root);
        fs::hard_link(root.join(&long), root.join(&other)).unwrap();
        let err = rename_through_temp(&dir, OsStr::new(&long), OsStr::new(&other)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(root.join(&long).is_file());
        fs::remove_file(root.join(&other)).unwrap();
        rename_through_temp(&dir, OsStr::new(&long), OsStr::new(&other)).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(root.join(&other)).unwrap(), "x");
    }

    #[test]
    fn copy_names_stay_within_the_longest_name() {
        let name = |name: &str, folder, n| copy_name(OsStr::new(name), folder, n);
        let file = format!("{}.txt", "a".repeat(251));
        let copy = name(&file, false, 1);
        assert_eq!(copy.len(), NAME_MAX);
        assert!(copy.to_str().unwrap().ends_with("a copy.txt"));
        let copy = name(&file, false, 12);
        assert_eq!(copy.len(), NAME_MAX);
        assert!(copy.to_str().unwrap().ends_with("a copy 12.txt"));
        let folder = "b".repeat(255);
        assert!(name(&folder, true, 1).to_str().unwrap().ends_with("b copy"));
        assert_eq!(name(&folder, true, 1).len(), NAME_MAX);
        // Cut at a character boundary.
        let wide = format!("{}.md", "é".repeat(126));
        let copy = name(&wide, false, 1);
        assert!(copy.len() <= NAME_MAX);
        assert!(copy.to_str().unwrap().ends_with("é copy.md"));
        assert_eq!(name("name.ext", false, 2), "name copy 2.ext");
    }

    #[test]
    fn a_copy_keeps_any_extension_that_fits_beside_a_stem() {
        let name = |name: &str, n| copy_name(OsStr::new(name), false, n).into_string().unwrap();
        let ext = |len| "e".repeat(len);
        // Around the old `NAME_MAX / 2` threshold, which dropped extensions
        // that fit.
        for len in [120, 121, 122, 127, 128] {
            let copy = name(&format!("x.{}", ext(len)), 1);
            assert_eq!(copy, format!("x copy.{}", ext(len)), "{len}");
        }
        // At the real limit: a one-byte stem, ` copy`, the dot and the
        // extension make exactly `NAME_MAX`.
        let fits = NAME_MAX - 1 - " copy".len() - 1;
        let copy = name(&format!("x.{}", ext(fits)), 1);
        assert_eq!(copy, format!("x copy.{}", ext(fits)));
        assert_eq!(copy.len(), NAME_MAX);
        // A longer stem is cut to leave the extension room.
        let copy = name(&format!("{}.{}", "s".repeat(50), ext(fits)), 1);
        assert_eq!(copy, format!("s copy.{}", ext(fits)));
        // ` copy 12` takes three bytes more.
        let fits_12 = fits - " 12".len();
        let copy = name(&format!("x.{}", ext(fits_12)), 12);
        assert_eq!(copy, format!("x copy 12.{}", ext(fits_12)));
        assert_eq!(copy.len(), NAME_MAX);
        // One byte more and no stem fits: the extension is part of the stem,
        // cut to fit.
        let copy = name(&format!("x.{}", ext(fits + 1)), 1);
        assert_eq!(
            copy,
            format!("x.{} copy", ext(NAME_MAX - 2 - " copy".len()))
        );
        assert_eq!(copy.len(), NAME_MAX);
        let copy = name(&format!("x.{}", ext(fits_12 + 1)), 12);
        assert!(copy.ends_with("e copy 12"));
        assert_eq!(copy.len(), NAME_MAX);
        // The stem must keep a whole character: a two-byte one fits beside
        // an extension a byte shorter, not beside the longest.
        let copy = name(&format!("é.{}", ext(fits - 1)), 1);
        assert_eq!(copy, format!("é copy.{}", ext(fits - 1)));
        let copy = name(&format!("é.{}", ext(fits)), 1);
        assert!(copy.ends_with("e copy"));
        assert!(copy.len() <= NAME_MAX);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_volume_trash_records_the_path_below_the_volume_top() {
        let path = Path::new("/media/disk/a/b/file");
        assert_eq!(freedesktop::below_top(path, 0), Path::new("file"));
        assert_eq!(freedesktop::below_top(path, 2), Path::new("a/b/file"));
        assert_eq!(
            freedesktop::below_top(path, 4),
            Path::new("media/disk/a/b/file")
        );
    }

    #[test]
    fn reference_ids_read_a_file_reference_url() {
        assert_eq!(
            reference_ids("file:///.file/id=6571367.2773272"),
            Some((6_571_367, 2_773_272))
        );
        assert_eq!(
            reference_ids("file:///.file/id=16777230.9/"),
            Some((16_777_230, 9))
        );
        assert_eq!(
            reference_ids("file:///.file/id=4294967295.9"),
            Some((-1, 9))
        );
        assert_eq!(reference_ids("file:///Users/x/a.txt"), None);
        assert_eq!(reference_ids("file:///.file/id=1"), None);
    }

    #[test]
    fn trash_identity_compares_like_with_like() {
        const FOLDER: u64 = 1_234;
        let seen = |url: (i32, u64), stat: (u64, u64)| Seen { url, stat };
        let entry = || seen((6_571_367, 2_773_272), (16_777_231, 2_773_272));
        let folder = || seen((6_571_367, FOLDER), (16_777_231, FOLDER));
        assert!(names_the_entry(entry(), folder()));
        let moved = seen((6_571_367, 2_773_272), (16_777_231, 5));
        assert!(!names_the_entry(moved, folder()));
        let swapped = seen((6_571_367, FOLDER), (16_777_231, 77));
        assert!(!names_the_entry(entry(), swapped));
        let other_volume = seen((42, FOLDER), (16_777_231, FOLDER));
        assert!(!names_the_entry(entry(), other_volume));
        let other_device = seen((6_571_367, FOLDER), (9, FOLDER));
        assert!(!names_the_entry(entry(), other_device));
        // Only comparing a URL volume id with an st_dev would accept this.
        let cross = seen((16_777_231, 2_773_272), (16_777_231, 2_773_272));
        assert!(!names_the_entry(cross, folder()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_reference_url_and_its_folder_name_one_volume() {
        use objc2_foundation::{NSString, NSURL};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "x").unwrap();
        let folder = File::open(dir.path()).unwrap();
        let seen = |path: &Path, stat| Seen {
            url: reference_ids(
                &NSURL::fileURLWithPath(&NSString::from_str(path.to_str().unwrap()))
                    .fileReferenceURL()
                    .unwrap()
                    .absoluteString()
                    .unwrap()
                    .to_string(),
            )
            .unwrap(),
            stat,
        };
        let entry = seen(
            &path,
            listing::stat_at(&folder, OsStr::new("a.txt")).unwrap().id,
        );
        let folder = seen(dir.path(), listing::identity(&folder).unwrap());
        assert!(names_the_entry(entry, folder));
    }

    /// A temporary folder the trash moves into the home trash, as
    /// `tests/fs_ops.rs` makes one; `None` (saying why) where there is none.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn trashable_temp() -> Option<(TempDir, PathBuf)> {
        #[cfg(target_os = "macos")]
        let base = std::env::temp_dir();
        #[cfg(target_os = "linux")]
        let base = match freedesktop::home_trash() {
            Ok(_) => match std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
                Some(dir) => PathBuf::from(dir),
                None => Path::new(&std::env::var_os("HOME").unwrap()).join(".local/share"),
            },
            Err(err) => {
                eprintln!("skipped: no home trash: {err}");
                return None;
            }
        };
        match tempfile::Builder::new()
            .prefix("fe-project-trash-")
            .tempdir_in(&base)
        {
            Ok(dir) => {
                let path = dunce::canonicalize(dir.path()).unwrap();
                Some((dir, path))
            }
            Err(err) => {
                eprintln!(
                    "skipped: no temporary folder under {}: {err}",
                    base.display()
                );
                None
            }
        }
    }

    /// Empties `name`, trashed from `parent`, from the trash: checking it is
    /// there off macOS, where the trash can be listed.
    #[cfg(target_os = "linux")]
    fn purge(parent: &Path, name: &str) {
        let items: Vec<_> = trash::os_limited::list()
            .unwrap()
            .into_iter()
            .filter(|item| item.original_parent == parent)
            .collect();
        let names: Vec<_> = items
            .iter()
            .map(|item| item.name.to_string_lossy())
            .collect();
        assert_eq!(names, [name]);
        trash::os_limited::purge_all(items).unwrap();
    }

    /// Empties `name` from `~/.Trash` where it can (reading it takes Full
    /// Disk Access); the name is the test's own.
    #[cfg(target_os = "macos")]
    fn purge(_parent: &Path, name: &str) {
        if let Some(home) = std::env::var_os("HOME") {
            let _ = fs::remove_file(Path::new(&home).join(".Trash").join(name));
        }
    }

    /// When a folder on an entry's path is swapped for a symlink.
    #[derive(Clone, Copy, PartialEq)]
    enum Swap {
        /// After the entry was found, before the move's last check.
        BeforeCheck,
        /// Between the move's last check and the move.
        AfterCheck,
    }

    /// Trashes `rel` after `swapped`, a folder on its way, was replaced with a
    /// symlink to `outside`, where the same names lead to a file to keep.
    fn trash_after_a_swap(base: &Path, swapped: &str, rel: &str, when: Swap) {
        let root = base.join("project");
        let outside = base.join("outside");
        let name = base.file_name().unwrap().to_str().unwrap();
        let file = format!("{rel}/{name}.txt");
        fs::create_dir_all(root.join(rel)).unwrap();
        fs::create_dir_all(outside.join(rel)).unwrap();
        fs::write(root.join(&file), "inside").unwrap();
        fs::write(outside.join(&file), "outside").unwrap();

        let opened = Root::open(&root).unwrap();
        let target = opened.resolve(Path::new(&file)).unwrap();
        // Swapped after the target was found: the folder moves away and a
        // symlink out of the root takes its place.
        let real = base.join(swapped);
        let moved = real.with_file_name("moved-away");
        let link_to = if swapped == "project" {
            outside.clone()
        } else {
            outside.join(rel)
        };
        let swap = {
            let (real, moved) = (real.clone(), moved.clone());
            move || {
                fs::rename(&real, &moved).unwrap();
                symlink(&link_to, &real).unwrap();
            }
        };
        match when {
            Swap::BeforeCheck => swap(),
            Swap::AfterCheck => race_tests::at(Point::Checked, swap),
        }

        let result = trash_target(&target);
        assert!(race_tests::reached(), "the swap was made");
        assert_eq!(
            fs::read_to_string(outside.join(&file)).unwrap(),
            "outside",
            "the file outside the root is never trashed"
        );
        let moved_file = if swapped == "project" {
            moved.join(&file)
        } else {
            moved.join(format!("{name}.txt"))
        };
        // On macOS, a swap before the reference URL is made and checked is
        // seen: the path no longer leads to the entry found, so it is refused.
        if cfg!(target_os = "macos") && when == Swap::BeforeCheck {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
            assert!(moved_file.exists());
            return;
        }
        // Otherwise the entry found goes, by its folder's handle or by its
        // file id, wherever its folder went.
        result.unwrap();
        assert!(!moved_file.exists());
        let trashed = format!("{name}.txt");
        if test_trash::real_held() {
            // Only the macOS and Linux tests reach the real trash.
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            purge(target.path.parent().unwrap(), &trashed);
        } else {
            let found = testing::trashed(&trashed);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(fs::read_to_string(&found[0]).unwrap(), "inside");
        }
    }

    #[test]
    fn trash_never_follows_a_parent_swapped_for_a_symlink() {
        for when in [Swap::BeforeCheck, Swap::AfterCheck] {
            let (_dir, base) = temp();
            trash_after_a_swap(&base, "project/a/b", "a/b", when);
        }
    }

    #[test]
    // Windows won't rename a folder while a handle holds it (or what is
    // in it), as this race must.
    #[cfg(unix)]
    fn trash_never_follows_a_root_swapped_for_a_symlink() {
        for when in [Swap::BeforeCheck, Swap::AfterCheck] {
            let (_dir, base) = temp();
            trash_after_a_swap(&base, "project", "a", when);
        }
    }

    /// [`trash_never_follows_a_parent_swapped_for_a_symlink`] through the
    /// system Trash, which it leaves the file in on macOS without Full Disk
    /// Access: run by hand with `--ignored`.
    #[test]
    #[ignore = "reaches the user's Trash"]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn the_system_trash_never_follows_a_parent_swapped_for_a_symlink() {
        let _real = testing::real_trash();
        for when in [Swap::BeforeCheck, Swap::AfterCheck] {
            let Some((_dir, base)) = trashable_temp() else {
                return;
            };
            trash_after_a_swap(&base, "project/a/b", "a/b", when);
        }
    }

    /// [`trash_never_follows_a_root_swapped_for_a_symlink`] through the
    /// system Trash: run by hand with `--ignored`.
    #[test]
    #[ignore = "reaches the user's Trash"]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn the_system_trash_never_follows_a_root_swapped_for_a_symlink() {
        let _real = testing::real_trash();
        for when in [Swap::BeforeCheck, Swap::AfterCheck] {
            let Some((_dir, base)) = trashable_temp() else {
                return;
            };
            trash_after_a_swap(&base, "project", "a", when);
        }
    }
}
