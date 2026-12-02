//! Replacing the project search's matches: the files of the search panel's
//! results, each matched again with [`Replacer`] in its text as it is now,
//! never with the results' ranges, which may be stale.
//!
//! - **Open files.** A file shown in any editor of any window
//!   ([`Workbench::open_editors`]) gets its replacements as one transaction
//!   of the user's on its buffer, left unsaved, so one undo in an editor of
//!   it (cmd-z, or vim's `u`) takes the whole file's back. It's a
//!   transaction of its own: one the user has open (a vim insert) is set
//!   aside meanwhile, neither joined nor closed. A file open in two windows
//!   (two buffers) gets it in both, and counts once.
//! - **Files not open.** Read off the main thread as [`loader::read`]
//!   reads them (decoded as [`Buffer::from_bytes`] decodes a file,
//!   detecting the encoding), so their encoding, BOM and line endings are
//!   kept; edited as one transaction on a headless [`EditorModel`]; and
//!   written off the main thread as a save writes ([`write_beneath`]: a new
//!   file beside it, synced, given its permissions, renamed over it),
//!   refusing a file changed since it was read. Known limit: nothing holds
//!   that model's history, so this change can't be undone from the UI.
//! - **Through the window's host.** Those reads and writes, and the
//!   checks below, are the host's ([`FsHost::beneath`] and the calls after
//!   it), so a remote window's go to its machine; their local impl is this
//!   module's code, which [`LocalProjectFs`] gives the workbench's local
//!   hosts ([`crate::local_hosts`]).
//! - **Within the project.** The project folder is the one the search
//!   searched ([`Boundary`]: its resolved path, device and inode then), and
//!   every file is opened beneath it a component at a time, following no
//!   symlink and waiting on no FIFO (the folder itself too, from `/`, so
//!   one moved with a folder above it and a symlink put in its place is
//!   refused): to check it first, to read it, and to
//!   write it, through its folder's handle rather than its path, so the
//!   write lands in that folder or nowhere. Right before the rename, the
//!   folder is opened from the project again and must be the same one, and
//!   the file must still be the one read. A folder or file swapped since for
//!   a symlink, a FIFO or another folder is skipped, and its new file
//!   removed.
//! - **Opened meanwhile.** One file at a time, a file a pane is reading
//!   into an editor is waited for, however long it takes, and a file open
//!   by then is replaced in its editor instead of saved, whatever its read
//!   found. One opened while it was being saved is waited for too: an
//!   editor that loaded the text from before the save then gets the
//!   replacement as well, as a transaction on its text as it is. Unedited,
//!   it then holds what the save wrote, so it's marked saved as of that
//!   save (its stamp as written, never looked up again), and one undo makes
//!   it differ from the disk. Edited, it holds neither the file it loaded
//!   nor the one on disk, so it keeps the text and stamp it loaded: saving
//!   it asks before overwriting, as for any file changed on disk.
//! - **Skipped files.** One that can't be read, is binary (has a NUL, open
//!   or not), isn't valid in its encoding, can't hold its replacements in
//!   it, or whose save is refused is left as it was and named in the
//!   outcome; the others are still replaced.
//! - **Edits left out.** A replacer may leave out matches whose replacement
//!   would break the file (structural rewriting's flagged matches:
//!   [`Checked::flagged`]), or have no edits for a file's text at all. The
//!   first are named in the outcome with their count, file by file, the
//!   others as skipped files.
//! - **Matches.** A byte-oriented regex can match inside a char; such a
//!   match is widened to whole chars, and matches that then overlap are
//!   made one replacement of their expansions in order, open file or not.

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fe_buffer::{Buffer, BufferId, DiskStamp, Origin, ProposedChange, SaveSnapshot};
use fe_editor::EditorModel;
use fe_gpui::EditorView;
use fe_host::{
    Beneath, BeneathRefused, Created, DirEntry, FsHost, ListReply, ListRequest, OpenRead, Placed,
    ReadAt, Stat, TrashRecord, WriteError, WriteExpect,
};
use fe_project::Replacer;
use gpui::{App, AppContext as _, AsyncApp, Entity};
use kiln_l10n::tr;

/// A reason a file was left as it was, as the message `tr!` names, a `String`.
macro_rules! why {
    ($($message:tt)*) => {
        String::from(tr!($($message)*))
    };
}

#[cfg(doc)]
use crate::loader;
use crate::{Workbench, lsp};

/// How often to look again at a pane reading a file being replaced.
const READ_WAIT: Duration = Duration::from_millis(10);

/// What makes a file's replacements: each match in its text, in order, as
/// a byte range, with what replaces it. A [`Replacer`], or one wrapped to
/// keep each match's case ([`super::Preserving`]), or a structural rewrite
/// ([`super::structural_search::StructuralReplacer`]).
pub(crate) trait MakeEdits: Send + Sync + 'static {
    fn edits(&self, text: &str) -> Edits;

    /// [`MakeEdits::edits`], with what was left out of them, or why there
    /// are none to make and the file is skipped.
    fn checked(&self, text: &str) -> Result<Checked, String> {
        Ok(Checked {
            edits: self.edits(text),
            flagged: 0,
        })
    }
}

/// A text's edits, and how many more there would be but that they'd break
/// it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Checked {
    pub(crate) edits: Edits,
    pub(crate) flagged: usize,
}

impl MakeEdits for Replacer {
    fn edits(&self, text: &str) -> Edits {
        Replacer::edits(self, text)
    }
}

/// A file to replace in: its path, and as the results name it.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) path: PathBuf,
    pub(crate) rel: String,
}

/// The project folder a search searched, on the host it's on: the path it
/// was given, that path resolved, and the folder's device and inode, as
/// they were ([`FsHost::beneath`]). The files not open are read and written
/// through that host.
#[derive(Clone)]
pub(crate) struct Boundary {
    beneath: Beneath,
    fs: Arc<dyn FsHost>,
}

impl Boundary {
    /// `root`'s now, on this machine, or why it can't be had.
    // Only the unix-only permission tests use it.
    #[cfg(all(test, unix))]
    pub(crate) fn of(root: &Path) -> io::Result<Boundary> {
        Boundary::on(crate::local_hosts().fs, root)
    }

    /// `root`'s now, on `fs`, or why it can't be had.
    pub(crate) fn on(fs: Arc<dyn FsHost>, root: &Path) -> io::Result<Boundary> {
        Ok(Boundary {
            beneath: fs.beneath(root)?,
            fs,
        })
    }
}

impl std::fmt::Debug for Boundary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Boundary")
            .field("beneath", &self.beneath)
            .finish_non_exhaustive()
    }
}

/// `root`'s folder now, on this machine ([`FsHost::beneath`]'s local impl).
#[cfg(unix)]
fn beneath_of(root: &Path) -> io::Result<Beneath> {
    use std::os::unix::fs::MetadataExt as _;
    let resolved = dunce::canonicalize(root)?;
    let metadata = std::fs::metadata(&resolved)?;
    Ok(Beneath {
        root: root.to_owned(),
        resolved,
        id: (metadata.dev(), metadata.ino()),
    })
}

#[cfg(windows)]
fn beneath_of(root: &Path) -> io::Result<Beneath> {
    let resolved = dunce::canonicalize(root)?;
    let folder = fe_project::beneath::open_folder(&resolved)?;
    Ok(Beneath {
        root: root.to_owned(),
        id: fe_project::beneath::identity(&folder)?,
        resolved,
    })
}

#[cfg(not(any(unix, windows)))]
fn beneath_of(_: &Path) -> io::Result<Beneath> {
    Err(io::ErrorKind::Unsupported.into())
}

/// What's said of a file `refused` left as it was.
fn why_of(refused: BeneathRefused) -> String {
    match refused {
        BeneathRefused::Outside => why!("workbench-search-why-outside"),
        BeneathRefused::Moved => why!("workbench-search-why-moved"),
        BeneathRefused::Gone => why!("workbench-search-why-gone"),
        BeneathRefused::LeftProject => why!("workbench-search-why-left-project"),
        BeneathRefused::NotRegular => why!("workbench-search-why-not-regular"),
        BeneathRefused::Changed => why!("workbench-search-why-changed"),
        BeneathRefused::Unreadable(error) => {
            why!("workbench-search-why-unreadable", error = error.to_string())
        }
        BeneathRefused::NotSaved(error) => {
            why!("workbench-search-why-not-saved", error = error.to_string())
        }
        BeneathRefused::Unsupported => why!("workbench-search-why-unsupported"),
    }
}

/// This machine's files as a window's hosts have them: `inner`'s
/// (fe-project's), with a project replace's reads and writes beneath the
/// folder it searched, which are this module's code, and the rereads of a
/// search's matching lines, as the search panel, `:vimgrep` and the TODO
/// picker opened their files ([`FsHost::open_read`]).
pub(crate) struct LocalProjectFs {
    inner: Arc<dyn FsHost>,
}

impl LocalProjectFs {
    pub(crate) fn new(inner: Arc<dyn FsHost>) -> Self {
        Self { inner }
    }
}

impl FsHost for LocalProjectFs {
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        self.inner.read(path)
    }

    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError> {
        self.inner.write_atomic(path, bytes, expect)
    }

    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        self.inner.stat(path)
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        self.inner.list_dir(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.canonicalize(path)
    }

    fn open_read(&self, path: &Path, how: &OpenRead) -> io::Result<Box<dyn ReadAt>> {
        let file = match how {
            OpenRead::Follow => File::open(path)?,
            OpenRead::NoFollow => super::open_regular(path)?,
            OpenRead::Beneath(root) => crate::quickfix_fill::open_regular_match(root, path)?,
        };
        Ok(Box::new(super::LocalReadAt(file)))
    }

    fn list_tree(&self, request: &ListRequest) -> ListReply {
        self.inner.list_tree(request)
    }

    fn create_recorded(
        &self,
        root: &Path,
        dir: &Path,
        name: &str,
        contents: &[u8],
        folder: bool,
    ) -> io::Result<Created> {
        self.inner
            .create_recorded(root, dir, name, contents, folder)
    }

    fn rename(&self, root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
        self.inner.rename(root, from, new_name)
    }

    fn duplicate_recorded(&self, root: &Path, path: &Path) -> io::Result<Placed> {
        self.inner.duplicate_recorded(root, path)
    }

    fn copy_into_recorded(&self, root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
        self.inner.copy_into_recorded(root, path, dir)
    }

    fn paste_name(
        &self,
        root: &Path,
        path: &Path,
        dir: &Path,
        planned: &[OsString],
    ) -> io::Result<OsString> {
        self.inner.paste_name(root, path, dir, planned)
    }

    fn move_into(&self, root: &Path, from: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
        self.inner.move_into(root, from, dir, name)
    }

    fn trash_recorded(&self, root: &Path, paths: &[PathBuf]) -> io::Result<Vec<TrashRecord>> {
        self.inner.trash_recorded(root, paths)
    }

    fn restores_from_trash(&self) -> bool {
        self.inner.restores_from_trash()
    }

    fn restore(&self, root: &Path, trashed: &mut TrashRecord) -> io::Result<PathBuf> {
        self.inner.restore(root, trashed)
    }

    fn in_trash(&self, trashed: &TrashRecord) -> io::Result<bool> {
        self.inner.in_trash(trashed)
    }

    fn exists(&self, root: &Path, path: &Path) -> io::Result<bool> {
        self.inner.exists(root, path)
    }

    fn truncate(&self, root: &Path, path: &Path) -> io::Result<()> {
        self.inner.truncate(root, path)
    }

    fn beneath(&self, root: &Path) -> io::Result<Beneath> {
        beneath_of(root)
    }

    fn check_beneath(&self, beneath: &Beneath, rel: &Path) -> Result<(), BeneathRefused> {
        open_beneath(beneath, rel).map(drop)
    }

    fn read_beneath(
        &self,
        beneath: &Beneath,
        rel: &Path,
    ) -> Result<(Vec<u8>, DiskStamp), BeneathRefused> {
        use std::io::Read as _;
        let mut file = open_beneath(beneath, rel)?;
        let read = (|| {
            let metadata = file.metadata()?;
            let stamp = DiskStamp::from_metadata(&metadata)?;
            let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
            file.read_to_end(&mut bytes)?;
            Ok((bytes, stamp))
        })();
        read.map_err(BeneathRefused::Unreadable)
    }

    fn write_beneath(
        &self,
        beneath: &Beneath,
        rel: &Path,
        bytes: &[u8],
        read: DiskStamp,
    ) -> Result<DiskStamp, BeneathRefused> {
        write_beneath(beneath, rel, bytes, read)
    }
}

/// What a replacement did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// The matches replaced.
    pub(crate) replaced: usize,
    /// The files they were in.
    pub(crate) files: usize,
    /// The files left as they were, as the results name them, with why.
    pub(crate) skipped: Vec<(String, String)>,
    /// The files with matches left as they were as replacing them would
    /// break the file ([`Checked::flagged`]), as the results name them,
    /// with how many.
    pub(crate) flagged: Vec<(String, usize)>,
}

impl Outcome {
    /// Counts `flagged` matches left as they were in the file the results
    /// name `rel`. A file matched more than once, as in several buffers,
    /// counts the most any of them had, so each match counts once.
    fn flag(&mut self, rel: &str, flagged: usize) {
        if flagged == 0 {
            return;
        }
        match self.flagged.iter_mut().find(|(seen, _)| seen == rel) {
            Some((_, most)) => *most = flagged.max(*most),
            None => self.flagged.push((rel.to_owned(), flagged)),
        }
    }

    /// The status line's message, and whether it's an error: some file, or
    /// some match of one, was skipped.
    pub(crate) fn message(&self) -> (String, bool) {
        let mut message = if self.replaced == 0 {
            tr!("workbench-search-replaced-nothing").to_string()
        } else {
            tr!(
                "workbench-search-replaced",
                occurrences = self.replaced,
                files = self.files
            )
            .to_string()
        };
        let flagged = self.flagged.iter().map(|(rel, matches)| {
            let why = why!("workbench-search-why-flagged", matches = *matches);
            (rel.clone(), why)
        });
        let skipped: Vec<_> = (self.skipped.iter().cloned().chain(flagged))
            .map(|(rel, why)| {
                tr!(
                    "workbench-search-skipped-file",
                    rel = rel.as_str(),
                    why = why.as_str()
                )
                .to_string()
            })
            .collect();
        let error = !skipped.is_empty();
        if error {
            message = tr!(
                "workbench-search-with-skipped",
                message = message,
                skipped = skipped.join(", ")
            )
            .to_string();
        }
        (message, error)
    }
}

/// Replaces `replacer`'s matches in `targets`, the search's files beneath
/// `boundary`: see the [module](self).
pub(crate) async fn replace<R: MakeEdits + ?Sized>(
    boundary: Boundary,
    targets: Vec<Target>,
    replacer: Arc<R>,
    cx: &mut AsyncApp,
) -> Outcome {
    let mut outcome = Outcome::default();
    let boundary = Arc::new(boundary);
    let located = cx
        .background_spawn({
            let boundary = boundary.clone();
            async move {
                (targets.into_iter())
                    .map(|target| {
                        let located = locate(&boundary, &target.path);
                        (target, located)
                    })
                    .collect::<Vec<_>>()
            }
        })
        .await;
    let mut found = Vec::new();
    for (target, located) in located {
        match located {
            Ok((rel, resolved)) => found.push((target, rel, resolved)),
            Err(why) => outcome.skipped.push((target.rel, why)),
        }
    }

    // The open files now; the others are read.
    let closed = cx.update(|cx| {
        let mut closed = Vec::new();
        for (target, rel, resolved) in found {
            let editors = editors_of(&resolved, cx);
            if editors.is_empty() {
                closed.push((target, rel, resolved));
            } else {
                replace_open(&target, &editors, &*replacer, &mut outcome, cx);
            }
        }
        closed
    });
    if closed.is_empty() {
        return outcome;
    }
    let read = cx.background_spawn({
        let (boundary, replacer) = (boundary.clone(), replacer.clone());
        async move {
            (closed.into_iter())
                .map(|(target, rel, resolved)| {
                    let read = read_closed(&boundary, &rel, &*replacer);
                    (target, rel, resolved, read)
                })
                .collect::<Vec<_>>()
        }
    });

    // One at a time, as editors may open them meanwhile: a file a pane is
    // reading is waited for, and one open by then is replaced in its editor,
    // whatever its read found.
    for (target, rel, resolved, read) in read.await {
        wait_unread(&resolved, cx).await;
        let prepared = cx.update(|cx| {
            let editors = editors_of(&resolved, cx);
            if !editors.is_empty() {
                replace_open(&target, &editors, &*replacer, &mut outcome, cx);
                return Ok(None);
            }
            let (buffer, made) = read?;
            if made.edits.is_empty() {
                outcome.flag(&target.rel, made.flagged);
                return Ok(None);
            }
            let prepared = prepare_closed(&resolved, buffer, made.edits)?;
            Ok(Some((prepared, made.flagged)))
        });
        let ((snapshot, replaced, read_stamp), flagged) = match prepared {
            Ok(Some(prepared)) => prepared,
            Ok(None) => continue,
            Err(why) => {
                outcome.skipped.push((target.rel, why));
                continue;
            }
        };
        #[cfg(test)]
        tests::gate(&target.rel).await;
        let saved = cx.background_spawn({
            let boundary = boundary.clone();
            async move { write_closed(&boundary, &rel, &snapshot, read_stamp) }
        });
        let saved_stamp = match saved.await {
            Ok(stamp) => stamp,
            Err(why) => {
                outcome.skipped.push((target.rel, why));
                continue;
            }
        };
        outcome.replaced += replaced;
        outcome.files += 1;
        outcome.flag(&target.rel, flagged);

        // An editor that loaded the file as it was before the save gets
        // the replacement too.
        wait_unread(&resolved, cx).await;
        cx.update(|cx| {
            let stale: Vec<_> = (editors_of(&resolved, cx).into_iter())
                .filter(|editor| editor.read(cx).model().buffer().disk_stamp() == Some(read_stamp))
                .collect();
            if stale.is_empty() {
                return;
            }
            // Unedited, each holds the text the save replaced, so once
            // replaced it holds what's on disk: saved, as of the save.
            let clean: Vec<_> = (stale.iter())
                .map(|editor| !editor.read(cx).model().is_dirty())
                .collect();
            let mut live = Outcome::default();
            replace_open(&target, &stale, &*replacer, &mut live, cx);
            if !live.skipped.is_empty() {
                for (rel, why) in live.skipped {
                    outcome
                        .skipped
                        .push((rel, why!("workbench-search-why-not-in-editor", why = why)));
                }
                return;
            }
            outcome.replaced += live.replaced.saturating_sub(replaced);
            for (rel, flagged) in live.flagged {
                outcome.flag(&rel, flagged);
            }
            for (editor, clean) in stale.into_iter().zip(clean) {
                if clean {
                    editor.update(cx, |view, cx| {
                        let mut buffer = view.model_mut().buffer_mut();
                        let snapshot = buffer.save_snapshot();
                        buffer.did_save_snapshot(&snapshot, Some(saved_stamp));
                        drop(buffer);
                        cx.notify();
                    });
                }
            }
        });
    }
    outcome
}

/// `path`, one of the search's files, relative to `boundary`'s folder and
/// resolved, if it's still a regular file beneath it; else why it's
/// skipped.
fn locate(boundary: &Boundary, path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let rel = (path.strip_prefix(&boundary.beneath.root))
        .map_err(|_| why!("workbench-search-why-outside"))?
        .to_owned();
    (boundary.fs)
        .check_beneath(&boundary.beneath, &rel)
        .map_err(why_of)?;
    let resolved = boundary.beneath.resolved.join(&rel);
    Ok((rel, resolved))
}

/// The file at `rel` beneath `beneath`'s folder, if that's still the folder
/// the search searched, every folder on the way is one (not a symlink),
/// and the file is a regular file; opened a component at a time, following
/// no symlink and waiting on no FIFO. Else why it's skipped.
fn open_beneath(beneath: &Beneath, rel: &Path) -> Result<File, BeneathRefused> {
    let (folder, name) = split(rel)?;
    open_in(&open_folder_beneath(beneath, folder)?, name)
}

/// `rel`'s folder, relative too, and its name.
fn split(rel: &Path) -> Result<(&Path, &OsStr), BeneathRefused> {
    let name = rel.file_name().ok_or(BeneathRefused::Outside)?;
    Ok((rel.parent().unwrap_or(Path::new("")), name))
}

/// The folder at `rel` beneath `boundary`'s folder, if that's still the
/// folder the search searched and every folder on the way is one, opened a
/// component at a time following no symlink; else why the file in it is
/// skipped.
#[cfg(unix)]
fn open_folder_beneath(beneath: &Beneath, rel: &Path) -> Result<File, BeneathRefused> {
    use std::{
        os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
        path::Component,
    };

    fn moved() -> BeneathRefused {
        BeneathRefused::Moved
    }
    let flags = SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // The folder itself, from the file system's root a component at a time
    // too: its resolved path has no symlink, so one on the way now means it
    // or a folder above it was swapped.
    let mut root = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(SEARCH | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open("/")
        .map_err(|_| moved())?;
    for name in beneath.resolved.components() {
        match name {
            Component::RootDir => {}
            Component::Normal(name) => {
                root = open_at(&root, name, flags, 0).map_err(|_| moved())?;
            }
            _ => return Err(moved()),
        }
    }
    let metadata = root.metadata().map_err(|_| moved())?;
    if (metadata.dev(), metadata.ino()) != beneath.id {
        return Err(moved());
    }
    let mut at = root;
    for name in rel.components() {
        let Component::Normal(name) = name else {
            return Err(BeneathRefused::Outside);
        };
        at = open_at(&at, name, flags, 0).map_err(|error| match error.raw_os_error() {
            Some(libc::ENOENT) => BeneathRefused::Gone,
            Some(libc::ELOOP | libc::ENOTDIR) => BeneathRefused::LeftProject,
            _ => BeneathRefused::Unreadable(error),
        })?;
    }
    Ok(at)
}

/// [`open_folder_beneath`] on Windows: the folder from its volume's root a
/// component at a time, then each folder on the way, following no symlink
/// or junction (fe-project's `beneath`).
#[cfg(windows)]
fn open_folder_beneath(folder: &Beneath, rel: &Path) -> Result<File, BeneathRefused> {
    use fe_project::beneath;
    use std::path::Component;

    fn moved() -> BeneathRefused {
        BeneathRefused::Moved
    }
    let root = beneath::open_folder(&folder.resolved).map_err(|_| moved())?;
    if beneath::identity(&root).ok() != Some(folder.id) {
        return Err(moved());
    }
    let mut at = root;
    for name in rel.components() {
        let Component::Normal(name) = name else {
            return Err(BeneathRefused::Outside);
        };
        at = beneath::open_folder_in(&at, name).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                BeneathRefused::Gone
            } else if beneath::is_link_or_not_folder(&error) {
                BeneathRefused::LeftProject
            } else {
                BeneathRefused::Unreadable(error)
            }
        })?;
    }
    Ok(at)
}

#[cfg(not(any(unix, windows)))]
fn open_folder_beneath(_: &Beneath, _: &Path) -> Result<File, BeneathRefused> {
    Err(BeneathRefused::Unsupported)
}

/// How folders are opened on the way to a file: only to look up what's in
/// them, which needs search permission alone (`O_SEARCH` on macOS, as
/// fe-project's walk opens them, and `O_PATH` on Linux), so a project
/// beneath a folder that can be searched but not read is reached as the
/// search reached it.
#[cfg(target_os = "macos")]
const SEARCH: libc::c_int = libc::O_SEARCH;
#[cfg(any(target_os = "linux", target_os = "android"))]
const SEARCH: libc::c_int = libc::O_PATH;
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "linux", target_os = "android"))
))]
const SEARCH: libc::c_int = libc::O_RDONLY;

/// The regular file `name` in `folder`, opened following no symlink and
/// waiting on no FIFO; else why it's skipped.
#[cfg(unix)]
fn open_in(folder: &File, name: &OsStr) -> Result<File, BeneathRefused> {
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let file = open_at(folder, name, flags, 0).map_err(|error| match error.raw_os_error() {
        Some(libc::ENOENT) => BeneathRefused::Gone,
        Some(libc::ELOOP | libc::ENOTDIR) => BeneathRefused::NotRegular,
        _ => BeneathRefused::Unreadable(error),
    })?;
    match file.metadata() {
        Ok(metadata) if metadata.is_file() => Ok(file),
        Ok(_) => Err(BeneathRefused::NotRegular),
        Err(error) => Err(BeneathRefused::Unreadable(error)),
    }
}

#[cfg(windows)]
fn open_in(folder: &File, name: &OsStr) -> Result<File, BeneathRefused> {
    use fe_project::beneath;
    let file = beneath::open_file_in(folder, name).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            BeneathRefused::Gone
        } else if beneath::is_link_or_not_folder(&error) {
            BeneathRefused::NotRegular
        } else {
            BeneathRefused::Unreadable(error)
        }
    })?;
    match file.metadata() {
        Ok(metadata) if metadata.is_file() => Ok(file),
        Ok(_) => Err(BeneathRefused::NotRegular),
        Err(error) => Err(BeneathRefused::Unreadable(error)),
    }
}

#[cfg(not(any(unix, windows)))]
fn open_in(_: &File, _: &OsStr) -> Result<File, BeneathRefused> {
    Err(BeneathRefused::Unsupported)
}

/// `openat(2)` of `name` in `folder`.
#[cfg(unix)]
fn open_at(
    folder: &File,
    name: &OsStr,
    flags: libc::c_int,
    mode: libc::c_uint,
) -> io::Result<File> {
    use std::{
        ffi::CString,
        os::unix::{
            ffi::OsStrExt as _,
            io::{AsRawFd as _, FromRawFd as _},
        },
    };
    let name =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: `folder` is an open file and `name` a NUL-terminated string.
    let fd = unsafe { libc::openat(folder.as_raw_fd(), name.as_ptr(), flags, mode) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened, and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Writes `snapshot` over the file at `rel` beneath `boundary`'s folder,
/// through its host ([`FsHost::write_beneath`]): nothing is written, and
/// why is returned, if it's not the file read, with `read_stamp`.
fn write_closed(
    boundary: &Boundary,
    rel: &Path,
    snapshot: &SaveSnapshot,
    read_stamp: DiskStamp,
) -> Result<DiskStamp, String> {
    let mut bytes = Vec::new();
    snapshot
        .write_to(&mut bytes)
        .map_err(|error| why!("workbench-search-why-not-saved", error = error.to_string()))?;
    (boundary.fs)
        .write_beneath(&boundary.beneath, rel, &bytes, read_stamp)
        .map_err(why_of)
}

/// Writes `bytes` over the file at `rel` beneath `beneath`'s folder, as a
/// save does (a new file beside it, written, synced and given its
/// permissions, then renamed over it), but through the folder opened beneath
/// the project, never by its path: so it writes there or nowhere. The file
/// must still be the one read, with `read_stamp`, and right before the
/// rename the folder must still be the one beneath the project at that path
/// and the file still the one read; else nothing is written and why is
/// returned. Returns the stamp of the file written ([`FsHost::write_beneath`]'s
/// local impl).
#[cfg(unix)]
fn write_beneath(
    beneath: &Beneath,
    rel: &Path,
    bytes: &[u8],
    read_stamp: DiskStamp,
) -> Result<DiskStamp, BeneathRefused> {
    use std::{
        ffi::OsString,
        io::Write as _,
        os::unix::{
            ffi::OsStrExt as _,
            fs::{MetadataExt as _, PermissionsExt as _},
            io::AsRawFd as _,
        },
        sync::atomic::{AtomicU64, Ordering},
    };

    static TEMPS: AtomicU64 = AtomicU64::new(0);
    let (folder_rel, name) = split(rel)?;
    let folder = open_folder_beneath(beneath, folder_rel)?;
    let as_read = |folder: &File| -> Result<std::fs::Metadata, BeneathRefused> {
        let metadata = (open_in(folder, name)?)
            .metadata()
            .map_err(BeneathRefused::Unreadable)?;
        match DiskStamp::from_metadata(&metadata) {
            Ok(stamp) if stamp == read_stamp => Ok(metadata),
            _ => Err(BeneathRefused::Changed),
        }
    };
    let mode = as_read(&folder)?.permissions().mode() & 0o7777;

    let mut temp_name = OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(
        ".replace-{}-{}",
        std::process::id(),
        TEMPS.fetch_add(1, Ordering::Relaxed)
    ));
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let temp = open_at(&folder, &temp_name, flags, 0o600).map_err(BeneathRefused::NotSaved)?;
    let remove_temp = |why: BeneathRefused| {
        if let Ok(name) = std::ffi::CString::new(temp_name.as_bytes()) {
            // SAFETY: `folder` is an open folder and `name` NUL-terminated.
            unsafe { libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), 0) };
        }
        why
    };
    #[cfg(target_os = "macos")]
    match open_in(&folder, name) {
        Ok(original) => {
            // SAFETY: both descriptors are open for the call; no state is passed.
            let copied = unsafe {
                libc::fcopyfile(
                    original.as_raw_fd(),
                    temp.as_raw_fd(),
                    std::ptr::null_mut(),
                    libc::COPYFILE_XATTR,
                )
            };
            if copied != 0 {
                log::warn!(
                    "{}: its extended attributes weren't kept: {}",
                    rel.display(),
                    io::Error::last_os_error()
                );
            }
        }
        Err(error) => log::warn!(
            "{}: its extended attributes weren't kept: {error:?}",
            rel.display()
        ),
    }
    let written = (|| {
        let mut out = io::BufWriter::new(&temp);
        out.write_all(bytes)?;
        out.flush()?;
        drop(out);
        temp.set_permissions(std::fs::Permissions::from_mode(mode))?;
        temp.sync_all()?;
        DiskStamp::from_metadata(&temp.metadata()?)
    })()
    .map_err(|error| remove_temp(BeneathRefused::NotSaved(error)))?;

    #[cfg(test)]
    tests::write_hook(tests::WriteStage::BeforeRename, rel);
    // Right before the rename: still the folder beneath the project, and
    // still the file read.
    let again = open_folder_beneath(beneath, folder_rel).map_err(remove_temp)?;
    let (folder_id, again_id) = (
        folder.metadata().map(|m| (m.dev(), m.ino())),
        again.metadata().map(|m| (m.dev(), m.ino())),
    );
    if folder_id.is_err() || folder_id.ok() != again_id.ok() {
        return Err(remove_temp(BeneathRefused::LeftProject));
    }
    as_read(&folder).map_err(remove_temp)?;
    let (from, to) = (
        std::ffi::CString::new(temp_name.as_bytes()),
        std::ffi::CString::new(name.as_bytes()),
    );
    let (Ok(from), Ok(to)) = (from, to) else {
        return Err(remove_temp(BeneathRefused::Outside));
    };
    let fd = folder.as_raw_fd();
    // SAFETY: `fd` is an open folder and both names NUL-terminated.
    if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
        let error = io::Error::last_os_error();
        return Err(remove_temp(BeneathRefused::NotSaved(error)));
    }
    // The rename on disk too, as far as the folder can be synced: its
    // handle is only for lookups, so it's opened to read for it.
    let read_flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    if let Ok(folder) = open_at(&folder, OsStr::new("."), read_flags, 0) {
        folder.sync_all().ok();
    }
    #[cfg(test)]
    tests::write_hook(tests::WriteStage::AfterRename, rel);
    Ok(written)
}

/// [`write_beneath`] on Windows, through fe-project's `beneath`: the same
/// steps and checks, but the new file keeps no permissions of the old one
/// (Windows has no mode to copy; a read-only file stays unwritten).
#[cfg(windows)]
fn write_beneath(
    folder_beneath: &Beneath,
    rel: &Path,
    bytes: &[u8],
    read_stamp: DiskStamp,
) -> Result<DiskStamp, BeneathRefused> {
    use fe_project::beneath;
    use std::{
        ffi::OsString,
        io::Write as _,
        sync::atomic::{AtomicU64, Ordering},
    };

    static TEMPS: AtomicU64 = AtomicU64::new(0);
    let (folder_rel, name) = split(rel)?;
    let folder = open_folder_beneath(folder_beneath, folder_rel)?;
    let as_read = |folder: &File| -> Result<(), BeneathRefused> {
        let metadata = (open_in(folder, name)?)
            .metadata()
            .map_err(BeneathRefused::Unreadable)?;
        match DiskStamp::from_metadata(&metadata) {
            Ok(stamp) if stamp == read_stamp => Ok(()),
            _ => Err(BeneathRefused::Changed),
        }
    };
    as_read(&folder)?;

    let mut temp_name = OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(
        ".replace-{}-{}",
        std::process::id(),
        TEMPS.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = beneath::create_new_in(&folder, &temp_name).map_err(BeneathRefused::NotSaved)?;
    let remove_temp = |why: BeneathRefused| {
        beneath::remove_file_in(&folder, &temp_name).ok();
        why
    };
    let written = (|| {
        let mut out = io::BufWriter::new(&temp);
        out.write_all(bytes)?;
        out.flush()?;
        drop(out);
        temp.sync_all()?;
        DiskStamp::from_metadata(&temp.metadata()?)
    })()
    .map_err(|error| remove_temp(BeneathRefused::NotSaved(error)))?;
    drop(temp);

    #[cfg(test)]
    tests::write_hook(tests::WriteStage::BeforeRename, rel);
    // Right before the rename: still the folder beneath the project, and
    // still the file read.
    let again = open_folder_beneath(folder_beneath, folder_rel).map_err(remove_temp)?;
    let folder_id = beneath::identity(&folder).ok();
    if folder_id.is_none() || folder_id != beneath::identity(&again).ok() {
        return Err(remove_temp(BeneathRefused::LeftProject));
    }
    as_read(&folder).map_err(remove_temp)?;
    beneath::rename_replacing_in(&folder, &temp_name, name)
        .map_err(|error| remove_temp(BeneathRefused::NotSaved(error)))?;
    #[cfg(test)]
    tests::write_hook(tests::WriteStage::AfterRename, rel);
    Ok(written)
}

#[cfg(not(any(unix, windows)))]
fn write_beneath(
    _: &Beneath,
    _: &Path,
    _: &[u8],
    _: DiskStamp,
) -> Result<DiskStamp, BeneathRefused> {
    Err(BeneathRefused::Unsupported)
}

/// The editors of every window's workbench showing the file at `path`,
/// resolved, as [`lsp::resolve`] resolves their paths.
fn editors_of(path: &Path, cx: &App) -> Vec<Entity<EditorView>> {
    (workbenches(cx).flat_map(|workbench| workbench.open_editors(cx)))
        .filter(|editor| {
            let model = editor.read(cx).model();
            model.path().is_some_and(|shown| {
                shown == path || lsp::resolve(shown).is_some_and(|shown| shown == path)
            })
        })
        .collect()
}

/// Every window's workbench.
fn workbenches(cx: &App) -> impl Iterator<Item = &Workbench> {
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.read(cx).ok())
}

/// Whether a pane of any window is reading the file at `path`, resolved,
/// into an editor, the host's launch read included, or a pending Save As
/// is to write it ([`crate::open::reserve`]): it lands in an editor then.
fn being_read(path: &Path, cx: &App) -> bool {
    let saving = (crate::open::reserved_paths().into_iter())
        .any(|saving| lsp::resolve(&saving).unwrap_or(saving) == path);
    saving
        || workbenches(cx).any(|workbench| {
            let panes = workbench.pane_group(cx).panes();
            let reading = (panes.iter())
                .flat_map(|pane| {
                    pane.read(cx)
                        .reading()
                        .map(Path::to_owned)
                        .collect::<Vec<_>>()
                })
                .chain(workbench.launch_reading(cx).map(Path::to_owned));
            reading
                .map(|reading| lsp::resolve(&reading).unwrap_or(reading))
                .any(|reading| reading == path)
        })
}

/// Until no pane is reading the file at `path`, resolved, however long
/// that takes.
async fn wait_unread(path: &Path, cx: &mut AsyncApp) {
    while cx.update(|cx| being_read(path, cx)) {
        cx.background_executor().timer(READ_WAIT).await;
    }
}

/// Replaces in the buffers `editors` show, `target`'s, matched in their text
/// now: one transaction each, left unsaved. The file counts once, however
/// many buffers it has (one per window that opened it); none is edited if
/// any is binary or is one the replacer makes no edits for.
fn replace_open(
    target: &Target,
    editors: &[Entity<EditorView>],
    replacer: &(impl MakeEdits + ?Sized),
    outcome: &mut Outcome,
    cx: &mut App,
) {
    let mut buffers: Vec<(BufferId, &Entity<EditorView>)> = Vec::new();
    for editor in editors {
        let buffer = editor.read(cx).model().buffer().id();
        if buffers.iter().all(|(seen, _)| *seen != buffer) {
            buffers.push((buffer, editor));
        }
    }
    let binary = (buffers.iter())
        .any(|(_, editor)| (editor.read(cx).model().buffer().text().to_string()).contains('\0'));
    if binary {
        outcome
            .skipped
            .push((target.rel.clone(), why!("workbench-search-why-binary")));
        return;
    }
    let mut made = Vec::with_capacity(buffers.len());
    for (_, editor) in buffers {
        let text = editor.read(cx).model().buffer().text().to_string();
        match replacer.checked(&text) {
            Ok(checked) => made.push((editor, text, checked)),
            Err(why) => {
                outcome.skipped.push((target.rel.clone(), why));
                return;
            }
        }
    }
    let mut replaced = 0;
    for (editor, text, checked) in made {
        outcome.flag(&target.rel, checked.flagged);
        let matched = editor.update(cx, |view, cx| {
            let model = view.model_mut();
            model.sync_display();
            let matched = checked.edits.len();
            if matched > 0 {
                let edits = coalesce(&text, checked.edits);
                let mut buffer = model.buffer_mut();
                let version = buffer.version();
                let mut change = ProposedChange::from_edits(buffer.current(), edits, Origin::User);
                change.accept_all(&mut buffer);
                buffer.note_edits_since(version);
            }
            cx.notify();
            matched
        });
        replaced = replaced.max(matched);
    }
    if replaced > 0 {
        outcome.replaced += replaced;
        outcome.files += 1;
    }
    // The other editors of those buffers show it on the next frame.
    for editor in editors {
        editor.update(cx, |_, cx| cx.notify());
    }
}

/// `edits`, in order, each widened to whole chars of `text`, and those that
/// then overlap, or insert at one place, made one: as [`ProposedChange`]
/// takes them, and as a closed file's buffer gets them too.
fn coalesce(text: &str, edits: Edits) -> Edits {
    let mut merged: Edits = Vec::with_capacity(edits.len());
    for (range, expansion) in edits {
        let start = text.floor_char_boundary(range.start);
        let end = text.ceil_char_boundary(range.end.max(start));
        match merged.last_mut() {
            Some((last, last_text))
                if start < last.end
                    || (last.start == last.end && start == end && start == last.start) =>
            {
                last.end = last.end.max(end);
                last_text.push_str(&expansion);
            }
            _ => merged.push((start..end, expansion)),
        }
    }
    merged
}

/// Reads the file at `rel` beneath `boundary`'s folder as the editor loads
/// files and matches its text, or why it's skipped. Runs off the main
/// thread.
fn read_closed(
    boundary: &Boundary,
    rel: &Path,
    replacer: &(impl MakeEdits + ?Sized),
) -> Result<(Buffer, Checked), String> {
    let (bytes, stamp) = (boundary.fs)
        .read_beneath(&boundary.beneath, rel)
        .map_err(why_of)?;
    let buffer = Buffer::from_bytes(&bytes, stamp)
        .map_err(|error| why!("workbench-search-why-unreadable", error = error.to_string()))?;
    let text = buffer.text().to_string();
    if text.contains('\0') {
        return Err(why!("workbench-search-why-binary"));
    }
    // Unedited, it can be written back only if it read cleanly.
    if let Err(error) = buffer.save_snapshot().write_to(io::sink()) {
        let label = buffer.encoding().label();
        return Err(why!(
            "workbench-search-why-invalid",
            label = label.to_string(),
            error = error.to_string()
        ));
    }
    let made = replacer.checked(&text)?;
    Ok((buffer, made))
}

/// `buffer`, read from `path` (resolved), with `edits` made as one
/// transaction on a model of it: what saving it writes, the number of
/// matches, and the stamp of the file as read.
fn prepare_closed(
    path: &Path,
    buffer: Buffer,
    edits: Edits,
) -> Result<(SaveSnapshot, usize, DiskStamp), String> {
    let read_stamp = buffer
        .disk_stamp()
        .ok_or_else(|| why!("workbench-search-why-cannot-tell"))?;
    let replaced = edits.len();
    let label = buffer.encoding().label();
    let edits = coalesce(&buffer.text().to_string(), edits);
    let mut model = EditorModel::new(buffer, Some(path.to_owned()));
    model.buffer_mut().edit(edits, Origin::User);
    // What the save will write, so one that would fail is skipped here.
    let snapshot = model.buffer().save_snapshot();
    if let Err(error) = snapshot.write_to(io::sink()) {
        return Err(why!(
            "workbench-search-why-unwritable",
            label = label.to_string(),
            error = error.to_string()
        ));
    }
    Ok((snapshot, replaced, read_stamp))
}

/// Replacements: each match's range, and its expansion.
pub(crate) type Edits = Vec<(Range<usize>, String)>;

#[cfg(test)]
#[path = "search_replace_tests.rs"]
mod tests;
