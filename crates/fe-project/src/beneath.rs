//! Files reached through open folders, never by path, as `openat` reaches
//! them (on Windows, its `win` counterparts): a folder is opened a name at a
//! time from one already open, following no symlink or junction, so what's
//! opened is beneath it or the open fails. For writers outside this crate
//! that must write beneath a project folder or nowhere (fe-workbench's
//! replace in files, and Update lane).

use kiln_l10n::tr;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Component, Path};

#[cfg(unix)]
pub use unix::{
    SEARCH, create_folder_in, create_new_in, create_new_with_mode_in, identity,
    is_link_or_not_folder, open_at, open_file_in, open_folder_in, read_link_in, remove_file_in,
    remove_folder_in, rename_replacing_in, symlink_in,
};
#[cfg(windows)]
pub use windows::{
    create_folder_in, create_new_in, identity, is_link_or_not_folder, open_file_in, open_folder_in,
    opened_path, remove_file_in, remove_folder_in, rename_replacing_in,
};

/// Opens the folder at absolute `path` a component at a time from the file
/// system's root (on Windows its volume's), to look up what's in it,
/// following no symlink or junction: one on the way fails the open.
pub fn open_folder(path: &Path) -> io::Result<File> {
    let unresolved = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            tr!("project-io-not-resolved-path").to_string(),
        )
    };
    if !path.is_absolute() {
        return Err(unresolved());
    }
    #[cfg(unix)]
    let mut at = unix::open_root()?;
    #[cfg(windows)]
    let mut at = windows::open_root(path)?;
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {}
            Component::Normal(name) => at = open_folder_in(&at, name)?,
            Component::CurDir | Component::ParentDir => return Err(unresolved()),
        }
    }
    Ok(at)
}

#[cfg(unix)]
mod unix {
    use super::OsStr;
    use std::ffi::{CString, OsString};
    use std::fs::File;
    use std::io;
    use std::os::unix::{
        ffi::{OsStrExt as _, OsStringExt as _},
        fs::{MetadataExt as _, OpenOptionsExt as _},
        io::{AsRawFd as _, FromRawFd as _},
    };

    /// How folders are opened on the way to a file: only to look up what's in
    /// them, which needs search permission alone (`O_SEARCH` on macOS, as
    /// this crate's walk opens them, and `O_PATH` on Linux), so a project
    /// beneath a folder that can be searched but not read is reached.
    #[cfg(target_os = "macos")]
    pub const SEARCH: libc::c_int = libc::O_SEARCH;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub const SEARCH: libc::c_int = libc::O_PATH;
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
    pub const SEARCH: libc::c_int = libc::O_RDONLY;

    pub(super) fn open_root() -> io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(SEARCH | libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open("/")
    }

    fn c_name(name: &OsStr) -> io::Result<CString> {
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    fn check(result: libc::c_int) -> io::Result<()> {
        match result {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// `openat(2)` of `name` in `folder`.
    pub fn open_at(
        folder: &File,
        name: &OsStr,
        flags: libc::c_int,
        mode: libc::c_uint,
    ) -> io::Result<File> {
        let name = c_name(name)?;
        // SAFETY: `folder` is an open file and `name` a NUL-terminated string.
        let fd = unsafe { libc::openat(folder.as_raw_fd(), name.as_ptr(), flags, mode) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just opened, and nothing else owns it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// Opens folder `name` in `folder`, to look up what's in it, following
    /// no symlink.
    pub fn open_folder_in(folder: &File, name: &OsStr) -> io::Result<File> {
        let flags = SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        open_at(folder, name, flags, 0)
    }

    /// Opens file `name` in `folder` to read, following no symlink and
    /// waiting on no FIFO.
    pub fn open_file_in(folder: &File, name: &OsStr) -> io::Result<File> {
        let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        open_at(folder, name, flags, 0)
    }

    /// Creates file `name` in `folder` to write, its owner's alone; fails if
    /// anything is there.
    pub fn create_new_in(folder: &File, name: &OsStr) -> io::Result<File> {
        create_new_with_mode_in(folder, name, 0o600)
    }

    /// [`create_new_in`] with permissions `mode`, less the umask.
    pub fn create_new_with_mode_in(
        folder: &File,
        name: &OsStr,
        mode: libc::c_uint,
    ) -> io::Result<File> {
        let flags =
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        open_at(folder, name, flags, mode)
    }

    /// Makes folder `name` in `folder`; fails if anything is there.
    pub fn create_folder_in(folder: &File, name: &OsStr) -> io::Result<()> {
        let name = c_name(name)?;
        // SAFETY: `folder` is an open folder and `name` NUL-terminated.
        check(unsafe { libc::mkdirat(folder.as_raw_fd(), name.as_ptr(), 0o777) })
    }

    /// Makes symlink `name` in `folder`, naming `target`; fails if anything
    /// is there.
    pub fn symlink_in(folder: &File, name: &OsStr, target: &OsStr) -> io::Result<()> {
        let (name, target) = (c_name(name)?, c_name(target)?);
        // SAFETY: as `create_folder_in`, both strings NUL-terminated.
        check(unsafe { libc::symlinkat(target.as_ptr(), folder.as_raw_fd(), name.as_ptr()) })
    }

    /// What symlink `name` in `folder` names.
    pub fn read_link_in(folder: &File, name: &OsStr) -> io::Result<OsString> {
        let name = c_name(name)?;
        let mut buffer = vec![0u8; 256];
        loop {
            // SAFETY: `folder` is an open folder, `name` NUL-terminated and
            // `buffer` valid for writes of its length.
            let read = unsafe {
                libc::readlinkat(
                    folder.as_raw_fd(),
                    name.as_ptr(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            let Ok(read) = usize::try_from(read) else {
                return Err(io::Error::last_os_error());
            };
            if read < buffer.len() {
                buffer.truncate(read);
                return Ok(OsString::from_vec(buffer));
            }
            buffer.resize(buffer.len() * 2, 0);
        }
    }

    /// Renames file `from` in `folder` to `to`, atomically replacing a file
    /// there.
    pub fn rename_replacing_in(folder: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (from, to) = (c_name(from)?, c_name(to)?);
        let fd = folder.as_raw_fd();
        // SAFETY: `fd` is an open folder and both names NUL-terminated.
        check(unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) })
    }

    fn unlink(folder: &File, name: &OsStr, flags: libc::c_int) -> io::Result<()> {
        let name = c_name(name)?;
        // SAFETY: `folder` is an open folder and `name` NUL-terminated.
        check(unsafe { libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), flags) })
    }

    /// Removes file or symlink `name` from `folder`.
    pub fn remove_file_in(folder: &File, name: &OsStr) -> io::Result<()> {
        unlink(folder, name, 0)
    }

    /// Removes empty folder `name` from `folder`.
    pub fn remove_folder_in(folder: &File, name: &OsStr) -> io::Result<()> {
        unlink(folder, name, libc::AT_REMOVEDIR)
    }

    /// The identity of open `file`: its device and inode.
    pub fn identity(file: &File) -> io::Result<(u64, u64)> {
        file.metadata().map(|found| (found.dev(), found.ino()))
    }

    /// Whether `error` is an open refused for a symlink there, or for
    /// something other than a folder where one was asked for.
    pub fn is_link_or_not_folder(error: &io::Error) -> bool {
        matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
    }
}

#[cfg(windows)]
mod windows {
    use super::{OsStr, Path};
    use std::fs::File;
    use std::io;

    use crate::listing::Access;
    use crate::win::{self, Open};

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        win::open_volume_root(path, Access::Search)
    }

    /// Opens folder `name` in `folder`, to look up what's in it, following
    /// no symlink or junction.
    pub fn open_folder_in(folder: &File, name: &OsStr) -> io::Result<File> {
        win::open_dir(folder, name, Access::Search)
    }

    /// Opens file `name` in `folder` to read, following no symlink or
    /// junction.
    pub fn open_file_in(folder: &File, name: &OsStr) -> io::Result<File> {
        win::open_in(folder, name, Open::Read)
    }

    /// Creates file `name` in `folder` to write; fails if anything is there.
    pub fn create_new_in(folder: &File, name: &OsStr) -> io::Result<File> {
        win::open_in(folder, name, Open::CreateNew)
    }

    /// Makes folder `name` in `folder`; fails if anything is there.
    pub fn create_folder_in(folder: &File, name: &OsStr) -> io::Result<()> {
        win::mkdir_at(folder, name)
    }

    /// Renames file `from` in `folder` to `to`, atomically replacing a file
    /// there.
    pub fn rename_replacing_in(folder: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        win::rename_replacing(folder, from, to)
    }

    /// Removes file `name` from `folder`.
    pub fn remove_file_in(folder: &File, name: &OsStr) -> io::Result<()> {
        win::remove_at(folder, name, false)
    }

    /// Removes empty folder `name` from `folder`.
    pub fn remove_folder_in(folder: &File, name: &OsStr) -> io::Result<()> {
        win::remove_at(folder, name, true)
    }

    /// The identity of open `file`: its volume's serial number and its index
    /// on the volume.
    pub fn identity(file: &File) -> io::Result<(u64, u64)> {
        win::identity(file)
    }

    /// Whether `error` is an open refused for a symlink or junction there,
    /// or for something other than a folder where one was asked for.
    pub fn is_link_or_not_folder(error: &io::Error) -> bool {
        win::is_symlink_error(error) || win::is_not_dir_error(error)
    }

    /// The real path of open `file`, as the system reports it for the
    /// handle: what the open reached, links included, whatever its path
    /// names since. Without a `\\?\` prefix.
    pub fn opened_path(file: &File) -> io::Result<std::path::PathBuf> {
        win::final_path(file)
    }
}
