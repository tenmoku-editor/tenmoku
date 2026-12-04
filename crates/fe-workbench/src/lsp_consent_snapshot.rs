//! Immutable, content-addressed snapshots of the extension packages whose
//! language servers, or debug adapters ([`crate::debug_consent`]), the user
//! granted (extensions record §1, Q5), and the rebasing of the paths a launch
//! names in a package onto its snapshot ([`Package`]). Each has a store of
//! its own ([`Store`]); what follows is the servers'.
//!
//! A granted server runs from `<consent file's dir>/extensions-lsp-packages/
//! <package hash>/`, never from the extension's live, mutable directory, so
//! an update or an edit can't change what a running server loads (a late
//! `require`, a child process) or what a restart runs before the user has
//! accepted the change. Without a consent file the store is a private
//! per-session temporary directory, made fresh and owned by the session.
//!
//! - **Made** off the main thread: the canonical directory is copied (never
//!   hard linked: an in-place rewrite of an installed file would change the
//!   snapshot) into a `.staging-*` directory, hashed from the copy, made
//!   read-only, and only then renamed to its hash, so a directory with a
//!   hash's name is finished once it is read-only. Its own write bits are
//!   cleared last, after the rename, as macOS 15 doesn't rename a directory
//!   its owner can't write. The publisher holds `<hash>.publishing.lock`
//!   exclusively from before the rename to after that, and a check that
//!   finds the snapshot unfinished waits on it and checks again, so only
//!   one a crash left there stays unfinished. A symlink is copied as one, unfollowed;
//!   one reaching back into the live directory makes the package not
//!   snapshottable, checked on every evaluation, reuse included. A reused
//!   snapshot is hashed again and checked read-only; a damaged one is
//!   replaced if nothing holds it, refused otherwise.
//! - **Kept** while a grant in the consent file names it, or a lock is held
//!   on its `<hash>.lock`: this app holds a shared one for each hash its
//!   servers currently have or have pending, and each launched process one
//!   until it is gone, so another app instance sharing the store never
//!   collects it. A lock file is never removed, so its identity is stable
//!   for everything waiting on it. Collected, off the main thread, only
//!   after taking that lock exclusively without blocking.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    fs, io,
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use kiln_l10n::verbatim;

use super::{REFUSED, SPELLING, UNRESOLVED, spell, stays_inside, under};
use crate::lsp_consent::{ConsentStore, Decision, on_path, package_hash_or_why};

/// Where the snapshots of one kind of program are kept, and which the user's
/// decisions keep.
#[derive(Clone, Copy)]
pub(crate) struct Store {
    /// Its directory, beside the consent file.
    pub(crate) dir: &'static str,
    /// The package hashes the consent file grants; `None` if it can't be
    /// read, so nothing is removed on a guess.
    pub(crate) granted: fn(&Path) -> Option<HashSet<String>>,
}

impl Default for Store {
    /// The language servers'.
    fn default() -> Self {
        Self {
            dir: STORE_DIR,
            granted: granted_servers,
        }
    }
}

/// The directory of the language servers' store.
const STORE_DIR: &str = "extensions-lsp-packages";
const STAGING: &str = ".staging-";
/// A lock file's suffix.
const LOCK: &str = verbatim!(".lock");
/// What a hash's name has after it in the name of the lock its publisher
/// holds while the snapshot is renamed but not yet read-only.
const PUBLISHING: &str = verbatim!(".publishing");

/// The steps of making a snapshot, as a failure names them: checking the
/// live package's links, hashing it, reusing a snapshot found, taking a
/// lock, making the staging directory, copying into it, publishing the
/// copy (hashed and made read-only) and renaming it to its hash.
const CHECK: &str = "check";
const HASH: &str = "hash";
const REUSE: &str = "reuse";
const LOCKING: &str = "lock";
const STAGE: &str = "stage";
const COPY: &str = "copy";
const PUBLISH: &str = "publish";
const RENAME: &str = "rename";

/// What error messages put between a step and its path, the paths of a
/// move, and a path and its error.
const SPACE: &str = verbatim!(" ");
const TO: &str = verbatim!(" -> ");
const BECAUSE: &str = verbatim!(": ");

/// `error`, met at `step` on `path`, as an error naming both; its kind kept.
fn failed(step: &str, path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{step}{SPACE}{}{BECAUSE}{error}", path.display()),
    )
}

/// [`failed`], for `map_err`.
fn at<'a>(step: &'a str, path: &'a Path) -> impl FnOnce(io::Error) -> io::Error + 'a {
    move |error| failed(step, path, error)
}

/// The snapshots of this app: shared by the evaluations that make them and
/// every launch and process that holds one.
#[derive(Clone, Default)]
pub(crate) struct Snapshots(Arc<Shared>);

#[derive(Default)]
struct Shared {
    /// Held for each making and each collection, so neither sees the other
    /// half done.
    state: Mutex<State>,
    /// The store's directory as the last evaluation set it, readable while
    /// one is under way.
    dir: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct State {
    store: Store,
    consent_file: Option<PathBuf>,
    /// Hashes this session keeps: its servers' current and pending
    /// invocations, and its own decisions.
    refs: HashSet<String>,
    /// A shared lock on the snapshot of each hash this session's servers
    /// currently have or have pending, for as long as it does.
    held: HashMap<String, fs::File>,
    /// The private store of a session without a consent file.
    temporary: Option<PathBuf>,
}

impl State {
    /// The store's directory; an error if a session without a consent file
    /// can't have its private one.
    fn dir(&mut self) -> io::Result<PathBuf> {
        if let Some(file) = &self.consent_file {
            return Ok(file
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .join(self.store.dir));
        }
        if self.temporary.is_none() {
            self.temporary = Some(private_temporary_dir()?);
        }
        Ok(self.temporary.clone().unwrap_or_default())
    }
}

/// A new directory only the user can use, in the temporary directory: one
/// that already exists, by any name, is never accepted, and nothing is
/// returned unless this call made it.
fn private_temporary_dir() -> io::Result<PathBuf> {
    private_dir_in(&std::env::temp_dir())
}

/// [`private_temporary_dir`] in `base`, for tests to reach a failure.
pub(crate) fn private_dir_in(base: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        let path = base.join(format!(
            "{}-{}-{}-{nanos:x}",
            verbatim!("fastedit-lsp-packages"),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        #[cfg(unix)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(not(unix))]
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(verbatim!(
        "no unused name for a private snapshot directory"
    )))
}

impl Drop for Shared {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        state.held.clear();
        if let Some(dir) = state.temporary.take() {
            make_writable(&dir);
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// A shared lock on a snapshot, released when dropped.
pub(crate) struct Hold {
    _lock: fs::File,
}

/// What a launched process keeps while it runs: its snapshot's lock, let go
/// when this is dropped, after which what's no longer kept is collected. To
/// be dropped after the process itself is.
pub(crate) struct Running {
    hold: Option<Hold>,
    snapshots: Snapshots,
}

impl Running {
    pub(crate) fn new(hold: Hold, snapshots: Snapshots) -> Self {
        Self {
            hold: Some(hold),
            snapshots,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.hold = None;
        self.snapshots.collect_in_background();
    }
}

/// A snapshot a launch runs from.
pub(crate) struct Held {
    pub(crate) hold: Hold,
    pub(crate) dir: PathBuf,
}

impl Snapshots {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn dir(&self) -> Option<PathBuf> {
        self.0
            .dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Starts work on the language servers' store of `consent_file` (or the
    /// private one): nothing else of this app touches it until the guard
    /// drops.
    pub(crate) fn begin(&self, consent_file: Option<&Path>) -> io::Result<Session<'_>> {
        self.begin_in(Store::default(), consent_file)
    }

    /// As [`Snapshots::begin`], on `store`.
    pub(crate) fn begin_in(
        &self,
        store: Store,
        consent_file: Option<&Path>,
    ) -> io::Result<Session<'_>> {
        let mut state = self.state();
        state.store = store;
        state.consent_file = consent_file.map(Path::to_owned);
        let dir = state.dir();
        *self.0.dir.lock().unwrap_or_else(PoisonError::into_inner) = dir.as_ref().ok().cloned();
        Ok(Session {
            state,
            dir: dir?,
            fresh: HashMap::new(),
        })
    }

    /// Takes a shared lock on the snapshot of `hash` and checks it, hashed
    /// again, is exactly that package. `None` if it's missing or isn't.
    /// Blocking: reads the package.
    pub(crate) fn hold(&self, hash: &str) -> Option<Held> {
        let dir = self.dir()?;
        if !is_hash(hash) {
            return None;
        }
        let lock = lock_file(&dir, hash).ok()?;
        lock.lock_shared().ok()?;
        let canonical = dunce::canonicalize(dir.join(hash)).ok()?;
        settled(&dir, &canonical, hash).is_ok().then_some(Held {
            hold: Hold { _lock: lock },
            dir: canonical,
        })
    }

    /// Collects what's no longer kept, on a thread of its own.
    pub(crate) fn collect_in_background(&self) {
        let this = self.clone();
        std::thread::spawn(move || {
            let mut state = this.state();
            if let Ok(dir) = state.dir() {
                collect(&dir, &state);
            }
        });
    }
}

/// The store while work on it is under way.
pub(crate) struct Session<'a> {
    state: MutexGuard<'a, State>,
    dir: PathBuf,
    /// The locks this session took on snapshots it made or found, until
    /// [`Session::keep`] settles which stay.
    fresh: HashMap<String, fs::File>,
}

impl Session<'_> {
    /// The canonical directory of the finished snapshot of `hash` if one is
    /// there and its content is that package, with a shared lock on it
    /// kept until the hash isn't [kept](Session::keep). Blocking.
    pub(crate) fn verified(&mut self, hash: &str) -> Option<PathBuf> {
        if !is_hash(hash) {
            return None;
        }
        let lock = lock_file(&self.dir, hash).ok()?;
        lock.lock_shared().ok()?;
        let dir = dunce::canonicalize(self.dir.join(hash)).ok()?;
        settled(&self.dir, &dir, hash).is_ok().then(|| {
            self.fresh.insert(hash.to_owned(), lock);
            dir
        })
    }

    /// A snapshot of the extension in the canonical directory `live`: its
    /// hash, and where it is, with a shared lock on it kept until the hash
    /// isn't [kept](Session::keep). Blocking: reads, and may copy, the
    /// package.
    pub(crate) fn snapshot(&mut self, live: &Path) -> io::Result<(String, PathBuf)> {
        // Whether it can be snapshotted at all depends on where it is, so
        // it's checked for a snapshot found as much as one made.
        check_live_links(live, live, Path::new(""))?;
        let hash = package_hash_or_why(live).map_err(at(HASH, live))?;
        if let Some(found) = self.reuse(&hash)? {
            return Ok((hash, found));
        }
        ensure_dir(&self.dir).map_err(at(STAGE, &self.dir))?;
        let (name, lock) = staging_slot(&self.dir)?;
        let staging = self.dir.join(&name);
        // Left by an earlier run of this process id: nothing holds it.
        make_writable(&staging);
        let _ = fs::remove_dir_all(&staging);
        let result = self
            .stage(live, &staging)
            .and_then(|()| self.publish(&staging));
        if result.is_err() {
            make_writable(&staging);
            let _ = fs::remove_dir_all(&staging);
        }
        drop(lock);
        result
    }

    /// The snapshot of `hash` if one is there: locked, hashed again and
    /// checked finished. One damaged is removed if nothing else holds it,
    /// and an error if something does.
    fn reuse(&mut self, hash: &str) -> io::Result<Option<PathBuf>> {
        let target = self.dir.join(hash);
        if !target.is_dir() {
            return Ok(None);
        }
        let lock = shared_lock(&self.dir, hash)?;
        let found = dunce::canonicalize(&target).map_err(at(REUSE, &target));
        let damage = match found.and_then(|found| settled(&self.dir, &found, hash).map(|()| found))
        {
            Ok(found) => {
                self.fresh.insert(hash.to_owned(), lock);
                return Ok(Some(found));
            }
            Err(damage) => damage,
        };
        // Damaged, or gone meanwhile.
        let path = lock_path(&self.dir, hash);
        lock.unlock().map_err(at(LOCKING, &path))?;
        if !try_exclusive(&lock, &path)? {
            return Err(failed(
                REUSE,
                &target,
                io::Error::other(format!(
                    "{}{damage}",
                    verbatim!("the snapshot is damaged and in use: ")
                )),
            ));
        }
        if target.is_dir() {
            make_writable(&target);
            fs::remove_dir_all(&target).map_err(at(REUSE, &target))?;
        }
        Ok(None)
    }

    /// Copies `live` to the new `staging`, refusing a symlink that reaches
    /// back into it.
    fn stage(&self, live: &Path, staging: &Path) -> io::Result<()> {
        fs::create_dir(staging).map_err(at(STAGE, staging))?;
        let staged = dunce::canonicalize(staging).map_err(at(STAGE, staging))?;
        copy_tree(live, live, staging, Path::new(""))?;
        // A relative link through a link of its own may still leave.
        check_links(live, &staged, &staged)
    }

    /// Makes what's in the staged copy read-only and renames it to the hash
    /// of its own content, under a shared lock on that hash, kept, and then
    /// makes the directory itself read-only; if one is there already, that
    /// one is used if it is sound.
    fn publish(&mut self, staging: &Path) -> io::Result<(String, PathBuf)> {
        let staged = dunce::canonicalize(staging).map_err(at(PUBLISH, staging))?;
        let hash = package_hash_or_why(&staged).map_err(at(PUBLISH, &staged))?;
        // Not the directory itself yet: macOS 15 refuses to rename a
        // directory its owner can't write (EACCES, on the GitHub runner's
        // APFS; T2083), where macOS 27 and Linux, renaming within one
        // directory, don't.
        make_readonly_within(staging)?;
        // Taken before the rename, so a collection removing this hash
        // finishes first and none starts after.
        let lock = shared_lock(&self.dir, &hash)?;
        // Held until the directory is read-only too, so a check of it
        // meanwhile waits rather than finding it unfinished. Another
        // publisher of this hash waits here, and its rename then fails.
        let publishing = publishing_lock(&self.dir, &hash, true)?;
        let target = self.dir.join(&hash);
        if let Err(error) = fs::rename(staging, &target) {
            // Another instance made it first (or something is in the way).
            let renamed = || {
                io::Error::new(
                    error.kind(),
                    format!(
                        "{RENAME}{SPACE}{}{TO}{}{BECAUSE}{error}",
                        staging.display(),
                        target.display()
                    ),
                )
            };
            let found = dunce::canonicalize(&target).map_err(|_| renamed())?;
            soundness(&found, &hash).map_err(|damage| {
                io::Error::new(
                    damage.kind(),
                    format!("{}{}{damage}", renamed(), verbatim!("; the one there: ")),
                )
            })?;
            make_writable(staging);
            fs::remove_dir_all(staging).map_err(at(PUBLISH, staging))?;
            self.fresh.insert(hash.clone(), lock);
            return Ok((hash, found));
        }
        #[cfg(test)]
        run_hooks(&AFTER_RENAME, &self.dir);
        // Until this, a check of it waits on `publishing`. One left by a
        // crash here stays unfinished: replaced if nothing holds it.
        set_readonly(&target)?;
        drop(publishing);
        let found = dunce::canonicalize(&target).map_err(at(RENAME, &target))?;
        self.fresh.insert(hash.clone(), lock);
        Ok((hash, found))
    }

    /// Keeps `hashes` through every collection of this session, and the
    /// locks on them; the locks on the rest are let go.
    pub(crate) fn keep(&mut self, hashes: HashSet<String>) {
        let fresh = std::mem::take(&mut self.fresh);
        let held = &mut self.state.held;
        held.retain(|hash, _| hashes.contains(hash));
        for (hash, lock) in fresh {
            if hashes.contains(&hash) {
                held.insert(hash, lock);
            }
        }
        self.state.refs = hashes;
    }

    /// Collects what's no longer kept.
    pub(crate) fn collect(&self) {
        collect(&self.dir, &self.state);
    }
}

/// Whether `found`, the snapshot of `hash` in the store `dir`, is
/// [sound](soundness), checked again once a publishing of it under way has
/// finished making it read-only.
fn settled(dir: &Path, found: &Path, hash: &str) -> io::Result<()> {
    if soundness(found, hash).is_ok() {
        return Ok(());
    }
    drop(publishing_lock(dir, hash, false)?);
    soundness(found, hash)
}

/// Whether the directory `dir` is the finished snapshot of `hash`: that
/// content, and nothing in it writable; or why not: what its content
/// hashes to, or what in it is writable or can't be read.
fn soundness(dir: &Path, hash: &str) -> io::Result<()> {
    let found = package_hash_or_why(dir)?;
    if found != hash {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}{found}", verbatim!("its content hashes to ")),
        ));
    }
    read_only(dir)
}

/// Nothing at or under `path` (never through a symlink) is writable; an
/// error naming the first that is, or that can't be checked.
fn read_only(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path).map_err(|error| on_path(path, error))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if !meta.permissions().readonly() {
        return Err(on_path(
            path,
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}{:o}",
                    verbatim!("writable, mode "),
                    permissions_mode(&meta)
                ),
            ),
        ));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(|error| on_path(path, error))? {
            read_only(&entry.map_err(|error| on_path(path, error))?.path())?;
        }
    }
    Ok(())
}

/// The mode bits, for a message; 0 off Unix.
fn permissions_mode(meta: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        meta.permissions().mode()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

/// Removes the snapshots and staging directories in `dir` that nothing
/// keeps and no lock holds.
fn collect(dir: &Path, state: &State) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    for name in names {
        if name.ends_with(LOCK) {
            continue;
        }
        if name.starts_with(STAGING) {
            collect_staging(dir, &name);
        } else if is_hash(&name) && !state.refs.contains(&name) {
            collect_snapshot(dir, &name, state);
        }
    }
}

/// An abandoned staging directory that nothing holds. Its lock file stays
/// (the names are reused, so it is never unlinked from under an opener).
fn collect_staging(dir: &Path, name: &str) {
    let Ok(lock) = lock_file(dir, name) else {
        return;
    };
    if lock.try_lock().is_err() {
        return;
    }
    let path = dir.join(name);
    make_writable(&path);
    let _ = fs::remove_dir_all(&path);
}

/// The snapshot of `hash`, if nothing holds it and no grant names it. Its
/// lock file stays, as others may be waiting on it.
fn collect_snapshot(dir: &Path, hash: &str, state: &State) {
    let Ok(lock) = lock_file(dir, hash) else {
        return;
    };
    // Held by a process running from it, or an app keeping it: left be.
    if lock.try_lock().is_err() {
        return;
    }
    // Read with the lock held, so a grant is either seen or can't be
    // launched from it.
    if granted_in_file(state).is_none_or(|granted| granted.contains(hash)) {
        return;
    }
    let path = dir.join(hash);
    make_writable(&path);
    if let Err(error) = fs::remove_dir_all(&path) {
        log::debug!("can't remove {}: {error}", path.display());
    }
}

/// The package hashes whose snapshots the decisions keep ([`Store`]).
fn granted_in_file(state: &State) -> Option<HashSet<String>> {
    match &state.consent_file {
        Some(file) => (state.store.granted)(file),
        None => Some(HashSet::new()),
    }
}

/// The package hashes the language servers' consent file grants.
fn granted_servers(file: &Path) -> Option<HashSet<String>> {
    let entries = ConsentStore::new(file).read().ok()?;
    Some(
        entries
            .into_values()
            .filter(|entry| entry.decision == Decision::Granted)
            .map(|entry| entry.invocation.package_hash)
            .collect(),
    )
}

/// Whether `name` is a package hash as
/// [`package_hash`](crate::lsp_consent::package_hash) writes it.
fn is_hash(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A staging name of this process's, free and locked: the lowest slot
/// whose lock nothing holds. The lock files are reused and never removed.
pub(crate) fn staging_slot(dir: &Path) -> io::Result<(String, fs::File)> {
    for slot in 0..1024 {
        let name = format!("{STAGING}{}-{slot}", std::process::id());
        let lock = lock_file(dir, &name)?;
        #[cfg(test)]
        run_hooks(&AFTER_OPEN, dir);
        if try_exclusive(&lock, &lock_path(dir, &name))? {
            return Ok((name, lock));
        }
    }
    Err(failed(
        STAGE,
        dir,
        io::Error::other(verbatim!("no free staging directory")),
    ))
}

/// `dir`, made, and only the user's if new.
fn ensure_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// `<name>.lock` in `dir`.
fn lock_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}{LOCK}"))
}

/// `<name>.lock` in `dir`, made if missing; an error names the step and
/// the path.
fn lock_file(dir: &Path, name: &str) -> io::Result<fs::File> {
    ensure_dir(dir).map_err(at(LOCKING, dir))?;
    let path = lock_path(dir, name);
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(at(LOCKING, &path))
}

/// [`lock_file`], with a shared lock taken on it.
fn shared_lock(dir: &Path, name: &str) -> io::Result<fs::File> {
    let lock = lock_file(dir, name)?;
    lock.lock_shared()
        .map_err(at(LOCKING, &lock_path(dir, name)))?;
    Ok(lock)
}

/// The lock held by the publisher of `hash` from before its rename until
/// the directory is read-only, taken exclusively or shared. Blocking.
fn publishing_lock(dir: &Path, hash: &str, exclusive: bool) -> io::Result<fs::File> {
    let name = format!("{hash}{PUBLISHING}");
    let lock = lock_file(dir, &name)?;
    let taken = if exclusive {
        lock.lock()
    } else {
        lock.lock_shared()
    };
    taken.map_err(at(LOCKING, &lock_path(dir, &name)))?;
    Ok(lock)
}

/// Takes `lock`, the file at `path`, exclusively if nothing holds it:
/// whether it did, or an error naming `path` if taking it failed.
fn try_exclusive(lock: &fs::File, path: &Path) -> io::Result<bool> {
    #[cfg(test)]
    let injected = LOCK_ERRORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(at, _)| at == path)
        .map(|&(_, errno)| io::Error::from_raw_os_error(errno));
    #[cfg(test)]
    if let Some(error) = injected {
        return Err(failed(LOCKING, path, error));
    }
    match lock.try_lock() {
        Ok(()) => Ok(true),
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(fs::TryLockError::Error(error)) => Err(failed(LOCKING, path, error)),
    }
}

/// Refuses a symlink anywhere under `dir` (the canonical live directory
/// `root`, `rel` the way to it) that reaches back into the live directory.
fn check_live_links(root: &Path, dir: &Path, rel: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir).map_err(at(CHECK, dir))? {
        let entry = entry.map_err(at(CHECK, dir))?;
        let path = entry.path();
        let rel = rel.join(entry.file_name());
        let kind = entry.file_type().map_err(at(CHECK, &path))?;
        if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(at(CHECK, &path))?;
            refuse_link(root, &rel, &target).map_err(at(CHECK, &path))?;
            if link_escapes(root, root, dir, &target) {
                return Err(failed(
                    CHECK,
                    &path,
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "{}{}",
                            rel.display(),
                            verbatim!(" reaches outside the package or the live directory")
                        ),
                    ),
                ));
            }
        } else if kind.is_dir() {
            check_live_links(root, &entry.path(), &rel)?;
        }
    }
    Ok(())
}

fn refuse_link(root: &Path, rel: &Path, target: &Path) -> io::Result<()> {
    if reaches_out(root, rel, target) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{}{}{}{}",
                rel.display(),
                verbatim!(" is a symlink to "),
                target.display(),
                verbatim!(", which reaches the live extension directory")
            ),
        ));
    }
    Ok(())
}

/// Copies `src`, under `root` (the live directory), to `dst`: files by
/// `fs::copy`, symlinks as symlinks, with the target unchanged.
fn copy_tree(root: &Path, src: &Path, dst: &Path, rel: &Path) -> io::Result<()> {
    let mut entries = fs::read_dir(src)
        .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
        .map_err(at(COPY, src))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let from = entry.path();
        let rel = rel.join(entry.file_name());
        let to = dst.join(entry.file_name());
        let kind = entry.file_type().map_err(at(COPY, &from))?;
        if kind.is_symlink() {
            let target = fs::read_link(&from).map_err(at(COPY, &from))?;
            refuse_link(root, &rel, &target).map_err(at(COPY, &from))?;
            symlink(&target, &to, &from).map_err(at(COPY, &to))?;
        } else if kind.is_dir() {
            fs::create_dir(&to).map_err(at(COPY, &to))?;
            copy_tree(root, &from, &to, &rel)?;
        } else if kind.is_file() {
            fs::copy(&from, &to).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "{COPY}{SPACE}{}{TO}{}{BECAUSE}{error}",
                        from.display(),
                        to.display()
                    ),
                )
            })?;
        } else {
            return Err(failed(
                COPY,
                &from,
                io::Error::other(verbatim!("not a file, directory or symlink")),
            ));
        }
    }
    Ok(())
}

/// A part of a path as [`within`] compares it.
#[derive(PartialEq)]
enum Part<'a> {
    Drive(u8),
    Share(&'a OsStr, &'a OsStr),
    Other(Component<'a>),
}

fn part(component: Component<'_>) -> Part<'_> {
    let Component::Prefix(prefix) = component else {
        return Part::Other(component);
    };
    match prefix.kind() {
        Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Part::Drive(drive),
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            Part::Share(server, share)
        }
        Prefix::Verbatim(_) | Prefix::DeviceNS(_) => Part::Other(component),
    }
}

/// [`Path::starts_with`], with `C:` the same as `\\?\C:`, and so a share:
/// Windows' `read_link` and `canonicalize` keep that on a path too long to do
/// without it, so one side may have it and the other not.
fn within(path: &Path, base: &Path) -> bool {
    let mut parts = path.components().map(part);
    base.components()
        .all(|component| parts.next() == Some(part(component)))
}

/// Whether the symlink at `rel` (under `root`) pointing at `target` leaves
/// the package: an absolute target in `root`, or a relative one climbing out
/// of it. One to an absolute path elsewhere doesn't reach package files.
fn reaches_out(root: &Path, rel: &Path, target: &Path) -> bool {
    if target.is_absolute() {
        let canonical = dunce::canonicalize(target).ok();
        // Into the live directory, or to a directory holding it (a path
        // through that reaches it).
        let reaches = |path: &Path| within(path, root) || within(root, path);
        return reaches(target) || canonical.is_some_and(|path| reaches(&path));
    }
    let mut depth = rel.components().count().saturating_sub(1) as i64;
    for part in target.components() {
        match part {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            // A prefix or root in a relative target: not a package path.
            Component::Prefix(_) | Component::RootDir => return true,
        }
        if depth < 0 {
            return true;
        }
    }
    false
}

/// After the copy: no symlink in it reaches out of it or into the live
/// package, whether or not its destination exists ([`link_escapes`]).
fn check_links(live: &Path, dir: &Path, staged: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir).map_err(at(CHECK, dir))? {
        let entry = entry.map_err(at(CHECK, dir))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(at(CHECK, &path))?;
        if kind.is_dir() {
            check_links(live, &path, staged)?;
        } else if kind.is_symlink()
            && link_escapes(
                staged,
                live,
                dir,
                &fs::read_link(&path).map_err(at(CHECK, &path))?,
            )
        {
            return Err(failed(
                CHECK,
                &path,
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    verbatim!("resolves outside the package"),
                ),
            ));
        }
    }
    Ok(())
}

/// Follows the symlink target `target` from the real directory `dir`, hop by
/// hop as the filesystem would (a `..` after a link applies to where the link
/// leads, a missing end is just appended): where it ends, and whether an
/// absolute link was used on the way. Bounded: `None` for a chain past 40 links
/// or a loop.
pub(crate) fn resolve(dir: &Path, target: &Path) -> Option<(PathBuf, bool)> {
    use std::collections::VecDeque;
    const MAX_LINKS: usize = 40;
    let push = |pending: &mut VecDeque<std::ffi::OsString>, path: &Path| {
        let parts: Vec<_> = path.components().collect();
        for part in parts.into_iter().rev() {
            pending.push_front(part.as_os_str().to_owned());
        }
    };
    let mut resolved = dir.to_owned();
    let mut absolute = false;
    let mut pending = VecDeque::new();
    push(&mut pending, target);
    let mut links = 0;
    while let Some(part) = pending.pop_front() {
        match Path::new(&part).components().next() {
            // A drive or UNC prefix starts the path; the root after it (or a
            // root alone, which keeps the current drive) keeps that prefix.
            Some(Component::Prefix(_)) => {
                resolved = PathBuf::from(&part);
                absolute = true;
            }
            Some(Component::RootDir) => {
                let mut root = PathBuf::new();
                if let Some(Component::Prefix(prefix)) = resolved.components().next() {
                    root.push(prefix.as_os_str());
                }
                root.push(&part);
                resolved = root;
                absolute = true;
            }
            Some(Component::ParentDir) => {
                resolved.pop();
            }
            Some(Component::Normal(name)) => {
                let here = resolved.join(name);
                if fs::symlink_metadata(&here).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    links += 1;
                    if links > MAX_LINKS {
                        return None;
                    }
                    push(&mut pending, &fs::read_link(&here).ok()?);
                } else {
                    resolved = here;
                }
            }
            _ => {}
        }
    }
    Some((resolved, absolute))
}

/// Whether the symlink with target `target`, in the real directory `dir` of
/// the package at `root` (the live directory, or the copy of it), reaches
/// what it mustn't, whether or not where it ends exists:
/// - an absolute target ends in the live directory `live`, or in one that
///   holds it (a path through it would reach the package's mutable files);
/// - a relative target leaves `root`, or gets out through an absolute link.
///
/// Containment is checked on the whole chain, so a missing destination, a
/// `..` or a link along the way is no way round it.
pub(crate) fn link_escapes(root: &Path, live: &Path, dir: &Path, target: &Path) -> bool {
    let Some((end, through_absolute)) = resolve(dir, target) else {
        return true;
    };
    if target.is_absolute() {
        within(&end, live) || within(live, &end)
    } else {
        through_absolute || !end.starts_with(root)
    }
}

#[cfg(unix)]
fn symlink(target: &Path, to: &Path, _from: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, to)
}

#[cfg(windows)]
fn symlink(target: &Path, to: &Path, from: &Path) -> io::Result<()> {
    if from.is_dir() {
        std::os::windows::fs::symlink_dir(target, to)
    } else {
        std::os::windows::fs::symlink_file(target, to)
    }
}

/// Clears the write bits of everything under `dir` (the execute bits
/// stay), symlinks left alone, but not of `dir` itself ([`set_readonly`]).
/// An error if any can't be.
fn make_readonly_within(dir: &Path) -> io::Result<()> {
    walk(dir, PUBLISH, &mut |path, _| {
        if path == dir {
            return Ok(());
        }
        set_readonly(path)
    })
}

/// Clears the write bits of `path` alone (the execute bits stay).
fn set_readonly(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path).map_err(at(PUBLISH, path))?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).map_err(at(PUBLISH, path))
}

/// Undoes [`make_readonly_within`] and [`set_readonly`], so the tree can be
/// removed.
pub(crate) fn make_writable(dir: &Path) {
    let _ = walk(dir, PUBLISH, &mut |path, is_dir| {
        let mut permissions = fs::metadata(path)?.permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = permissions.mode() | if is_dir { 0o700 } else { 0o200 };
            permissions.set_mode(mode);
        }
        #[cfg(not(unix))]
        {
            let _ = is_dir;
            // Clearing the read-only attribute is the intent; Windows has no mode bits to widen.
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
        }
        fs::set_permissions(path, permissions)
    });
}

/// Visits `root` and everything under it, a directory after what's in it,
/// never through a symlink; the first error stops it. Its own errors name
/// `step` and the path they were met on.
fn walk(
    root: &Path,
    step: &str,
    visit: &mut dyn FnMut(&Path, bool) -> io::Result<()>,
) -> io::Result<()> {
    let meta = fs::symlink_metadata(root).map_err(at(step, root))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let is_dir = meta.is_dir();
    if is_dir {
        // Writable first so it can be listed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut permissions = meta.permissions();
            permissions.set_mode(permissions.mode() | 0o700);
            fs::set_permissions(root, permissions).map_err(at(step, root))?;
        }
        for entry in fs::read_dir(root).map_err(at(step, root))? {
            walk(&entry.map_err(at(step, root))?.path(), step, visit)?;
        }
    }
    visit(root, is_dir)
}

/// The path list separator.
pub(crate) const LIST_SEPARATOR: char = if cfg!(windows) { ';' } else { ':' };

/// How a launch uses a name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    /// The executable, or an argument as a whole: a flag if it starts with
    /// `-`.
    Argument,
    /// The value of a `--flag=value`: a path however it starts.
    FlagValue,
}

/// A package, where it's installed and the snapshot of it a launch runs
/// from: rebases what a launch names in the one onto the other.
#[derive(Clone, Copy)]
pub(crate) struct Package<'a> {
    /// Its canonical installed directory.
    pub(crate) live: &'a Path,
    pub(crate) snapshot: &'a Path,
    /// What a language server's evaluation bound each name to, as its
    /// invocation's `script_hashes` record it. An adapter's evaluation writes
    /// its names by their paths under `live`, so binds none.
    pub(crate) recorded: Option<&'a BTreeMap<String, String>>,
}

impl Package<'_> {
    fn recorded(&self, name: &str) -> Option<&str> {
        Some(self.recorded?.get(name)?.as_str())
    }

    /// Where `name`, a path in the package, is in the snapshot: the same
    /// relative path, the package's root being the snapshot's. `None` if it
    /// doesn't name a path inside the package.
    pub(crate) fn rebase(&self, name: &str, named: Named) -> Option<PathBuf> {
        // As evaluation bound it in the snapshot, whatever the live directory
        // holds now.
        if let Some(hashed) = self.recorded(name) {
            // By the spelling evaluation recorded (a symlink's own name, a path
            // through an alias of the package directory, a `..` after a
            // symlink), not the canonical target that was hashed: a symlinked
            // entrypoint then runs as itself, so what it finds relative to `$0`
            // is where it was written. The snapshot keeps its symlinks, so the
            // spelling reaches the file hashed. None is recorded when the
            // canonical path is the spelling.
            if let Some((_, spelled)) = hashed.split_once(SPELLING) {
                return Some(under(self.snapshot, spelled));
            }
            let recorded = hashed.split_once(' ')?.1;
            let recorded = Path::new(recorded);
            return Some(under(self.snapshot, recorded.strip_prefix(self.live).ok()?));
        }
        let spelled = self.unrecorded_spelling(name)?;
        let dot_dot = has_dot_dot(&spelled);
        let path = under(self.snapshot, spelled);
        // A path with `..` is bound whether or not the snapshot has it, as the
        // live directory may come to. A whole flag isn't a path (its value is
        // bound).
        let whole_flag = named == Named::Argument && name.starts_with('-');
        // An absolute name is the package's even if the file is gone from the
        // snapshot (it then fails there, not in the live directory).
        ((dot_dot && !whole_flag) || Path::new(name).is_absolute() || path.exists()).then_some(path)
    }

    /// How `name`, which evaluation recorded nothing for, is spelled in the
    /// package, `..` kept (it can't be settled without the files, so it's bound
    /// as spelled and the snapshot resolves it, never collapsed). `None` if it
    /// isn't a path inside the package, going by its spelling.
    fn unrecorded_spelling(&self, name: &str) -> Option<PathBuf> {
        if name.is_empty() || self.recorded(name).is_some() {
            return None;
        }
        let joined = self.live.join(name);
        let spelled = spell(joined.strip_prefix(self.live).ok()?, |_| false)?;
        stays_inside(&spelled).then_some(spelled)
    }

    /// Whether `name` is a path with `..` that [`Package::rebase`] binds as
    /// spelled but that, followed through the snapshot's links, ends outside
    /// it: a `..` after a link applies to where the link leads, so
    /// `link/link/../../x` with `link -> .` leaves the package though it never
    /// climbs out by its spelling.
    fn escapes(&self, name: &str) -> bool {
        // Every spelling `rebase` can bind, a whole argument that starts with
        // `-` included: it binds one the snapshot has, and a link can lead out.
        let marked = self
            .recorded(name)
            .filter(|hashed| hashed.starts_with(UNRESOLVED))
            .and_then(|hashed| hashed.split_once(SPELLING))
            .map(|(_, spelled)| PathBuf::from(spelled));
        let Some(spelled) = marked.or_else(|| self.unrecorded_spelling(name)) else {
            return false;
        };
        has_dot_dot(&spelled) && link_escapes(self.snapshot, self.live, self.snapshot, &spelled)
    }

    /// Whether a launch with `name` would reach the live directory or leave the
    /// snapshot: an absolute path into the live package that
    /// [`Package::rebase`] can't bind, or a path that
    /// [escapes](Package::escapes) it.
    pub(crate) fn unbound(&self, name: &str, named: Named) -> bool {
        self.recorded(name)
            .is_some_and(|hashed| hashed.starts_with(REFUSED))
            || (Path::new(name).starts_with(self.live) && self.rebase(name, named).is_none())
            || self.escapes(name)
    }

    /// The entries of `text` if it's a path list with an entry in the live
    /// package by its absolute path, rather than one path: not one evaluation
    /// recorded, nor one the snapshot has.
    fn list<'t>(&self, text: &'t str, named: Named) -> Option<Vec<&'t str>> {
        if !text.contains(LIST_SEPARATOR) || self.recorded(text).is_some() {
            return None;
        }
        let entries: Vec<&str> = text.split(LIST_SEPARATOR).collect();
        let listed = (entries.iter()).any(|entry| self.holds(self.entry_path(entry).1));
        let one = || (self.rebase(text, named)).is_some_and(|path| path.exists());
        (listed && !one()).then_some(entries)
    }

    /// Whether `name` is an absolute path in the live package by its spelling.
    fn holds(&self, name: &str) -> bool {
        Path::new(name).starts_with(self.live)
    }

    /// What's before the path in an entry of a list, and the path: an entry in
    /// the live package by its absolute path may follow a `key=`, or a
    /// switch's letter (`-I<path>`).
    fn entry_path<'t>(&self, entry: &'t str) -> (&'t str, &'t str) {
        let at = (entry.find(&*self.live.to_string_lossy()))
            .filter(|at| {
                let before = &entry[..*at];
                let letter = before.strip_prefix('-').is_some_and(|switch| {
                    let mut letters = switch.chars();
                    letters.next().is_some_and(|c| c != '-') && letters.next().is_none()
                });
                letter || before.ends_with('=')
            })
            .unwrap_or(0);
        entry.split_at(at)
    }

    /// `text`, a path or a list of them, with each in the package on the
    /// snapshot; `None` if none is. Of a list, only absolute entries are the
    /// package's.
    pub(crate) fn rebase_text(&self, text: &str, named: Named) -> Option<String> {
        let Some(entries) = self.list(text, named) else {
            let path = self.rebase(text, named)?;
            return Some(path.to_string_lossy().into_owned());
        };
        let rebased = entries.into_iter().map(|entry| {
            let (flag, path) = self.entry_path(entry);
            (self.holds(path))
                .then(|| self.rebase(path, Named::FlagValue))
                .flatten()
                .map_or(entry.to_owned(), |path| format!("{flag}{}", path.display()))
        });
        Some(
            rebased
                .collect::<Vec<_>>()
                .join(LIST_SEPARATOR.encode_utf8(&mut [0; 4])),
        )
    }

    /// [`Package::unbound`] of the path `text`, or of an entry of the list.
    pub(crate) fn text_unbound(&self, text: &str, named: Named) -> bool {
        match self.list(text, named) {
            Some(entries) => (entries.into_iter())
                .map(|entry| self.entry_path(entry).1)
                .any(|path| self.holds(path) && self.unbound(path, Named::FlagValue)),
            None => self.unbound(text, named),
        }
    }

    /// The argument `arg` with the path, or the paths of the list, it is, or
    /// its flag's value is, rebased.
    pub(crate) fn bind_arg(&self, arg: &str) -> String {
        if let Some(bound) = self.rebase_text(arg, Named::Argument) {
            return bound;
        }
        if let Some((flag, value)) = flag_value(arg)
            && let Some(bound) = self.rebase_text(value, Named::FlagValue)
        {
            return format!("{flag}{bound}");
        }
        arg.to_owned()
    }

    /// [`Package::unbound`] of the argument `arg` or its flag's value.
    pub(crate) fn arg_unbound(&self, arg: &str) -> bool {
        self.text_unbound(arg, Named::Argument)
            || flag_value(arg).is_some_and(|(_, value)| self.text_unbound(value, Named::FlagValue))
    }
}

/// A `--flag=value`, split after its `=`.
fn flag_value(arg: &str) -> Option<(&str, &str)> {
    let at = arg.strip_prefix('-')?.find('=')?;
    Some(arg.split_at(at + 2))
}

fn has_dot_dot(spelled: &Path) -> bool {
    spelled
        .components()
        .any(|part| part == Component::ParentDir)
}

/// What a test runs in [`staging_slot`] between opening a staging lock file
/// and locking it, for the store directory it was set for.
#[cfg(test)]
type Hook = Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
static AFTER_OPEN: Mutex<Vec<(PathBuf, Hook)>> = Mutex::new(Vec::new());

/// What a test runs in [`Session::publish`] between the rename and making
/// the directory read-only, for the store directory it was set for.
#[cfg(test)]
static AFTER_RENAME: Mutex<Vec<(PathBuf, Hook)>> = Mutex::new(Vec::new());

/// Lock files whose taking without blocking a test fails, with the errno.
#[cfg(test)]
static LOCK_ERRORS: Mutex<Vec<(PathBuf, i32)>> = Mutex::new(Vec::new());

/// Has `hook` run between the open and the lock in [`staging_slot`] of `dir`.
#[cfg(all(test, unix))]
pub(crate) fn pause_after_open(dir: PathBuf, hook: Hook) {
    AFTER_OPEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((dir, hook));
}

/// Has `hook` run between the rename and the read-only of the directory
/// itself in [`Session::publish`] of `dir`.
#[cfg(all(test, unix))]
fn pause_after_rename(dir: PathBuf, hook: Hook) {
    AFTER_RENAME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((dir, hook));
}

/// Has every taking without blocking of the lock file `path` fail with
/// `errno`.
#[cfg(all(test, unix))]
fn fail_lock(path: PathBuf, errno: i32) {
    LOCK_ERRORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((path, errno));
}

#[cfg(test)]
fn run_hooks(hooks: &Mutex<Vec<(PathBuf, Hook)>>, dir: &Path) {
    let hook = hooks
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(at, _)| at == dir)
        .map(|(_, hook)| hook.clone());
    if let Some(hook) = hook {
        hook();
    }
}

/// A collection of `dir` that keeps nothing and finds no grants, for tests.
#[cfg(all(test, unix))]
pub(crate) fn collect_unkept(dir: &Path) {
    collect(dir, &State::default());
}

/// Windows paths have drives and UNC prefixes the walk mustn't lose.
#[cfg(all(test, windows))]
mod windows_tests {
    use std::path::Path;

    use super::{link_escapes, resolve};

    #[test]
    fn a_drive_or_unc_prefix_survives_resolution() {
        let (end, absolute) = resolve(
            Path::new(r"C:\state\ext"),
            Path::new(r"C:\state\other\..\ext\future.js"),
        )
        .unwrap();
        assert!(absolute);
        assert_eq!(end, Path::new(r"C:\state\ext\future.js"));
        let (end, _) = resolve(
            Path::new(r"\\server\share\ext"),
            Path::new(r"\\server\share\other\..\ext\x"),
        )
        .unwrap();
        assert_eq!(end, Path::new(r"\\server\share\ext\x"));
    }

    #[test]
    fn a_dangling_absolute_target_into_the_live_package_is_refused() {
        let live = Path::new(r"C:\state\ext");
        assert!(link_escapes(
            live,
            live,
            live,
            Path::new(r"C:\state\other\..\ext\future.js")
        ));
        assert!(!link_escapes(
            live,
            live,
            live,
            Path::new(r"C:\elsewhere\missing")
        ));
    }
}

#[cfg(all(test, windows))]
#[path = "lsp_consent_snapshot_windows_tests.rs"]
mod windows_fs_tests;

/// Publishing racing a check of the same snapshot, and the causes of
/// failures to take a lock or walk a staged copy (T2083).
#[cfg(all(test, unix))]
mod cause_and_race_tests {
    use std::{
        fs, io,
        os::unix::fs::PermissionsExt as _,
        path::{Path, PathBuf},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::Duration,
    };

    use fe_lsp::ServerSpec;
    use gpui::TestAppContext;

    use super::{
        LOCK, PUBLISH, STAGING, STORE_DIR, Snapshots, fail_lock, pause_after_open,
        pause_after_rename, soundness, walk,
    };
    use crate::{
        CONSENT_FILE, ExtensionServer, grant_extension_server, pending_extension_consents,
        set_extension_consent_file, set_extension_servers,
    };

    /// A canonical package directory in `dir`.
    fn package(dir: &Path) -> PathBuf {
        let live = dir.join("ext");
        fs::create_dir_all(live.join("lib")).unwrap();
        fs::write(live.join("server.sh"), "true\n").unwrap();
        fs::write(live.join("lib/util.sh"), "VALUE=1\n").unwrap();
        dunce::canonicalize(live).unwrap()
    }

    /// The snapshot of `live` made by an instance of its own, in the store
    /// beside `consent`: its hash and directory, or the error's text.
    fn snapshot_alone(consent: &Path, live: &Path) -> Made {
        let snapshots = Snapshots::default();
        let mut session = snapshots.begin(Some(consent)).map_err(|e| e.to_string())?;
        session.snapshot(live).map_err(|error| error.to_string())
    }

    /// Has `hook` run once, the first time a seam reaches it.
    fn once(hook: impl Fn() + Send + Sync + 'static) -> Arc<dyn Fn() + Send + Sync> {
        let first = AtomicBool::new(true);
        Arc::new(move || {
            if first.swap(false, Ordering::SeqCst) {
                hook();
            }
        })
    }

    /// A seam that tells `reached` and then waits for `go`.
    fn pausing(reached: mpsc::Sender<()>, go: mpsc::Receiver<()>) -> Arc<dyn Fn() + Send + Sync> {
        let channels = Mutex::new((reached, go));
        once(move || {
            let (reached, go) = &*channels.lock().unwrap();
            reached.send(()).unwrap();
            go.recv().unwrap();
        })
    }

    /// What [`snapshot_alone`] made, or its error's text.
    type Made = Result<(String, PathBuf), String>;

    /// `snapshot_alone` on a thread of its own, and whether it has ended.
    fn spawn_snapshot(
        consent: &Path,
        live: &Path,
    ) -> (std::thread::JoinHandle<Made>, mpsc::Receiver<()>) {
        let (consent, live) = (consent.to_owned(), live.to_owned());
        let (ended_tx, ended_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let made = snapshot_alone(&consent, &live);
            // Nothing may be asking.
            let _ = ended_tx.send(());
            made
        });
        (thread, ended_rx)
    }

    #[test]
    fn a_check_while_a_snapshot_is_published_waits_for_it_and_reuses_it() {
        let dir = tempfile::tempdir().unwrap();
        let live = package(dir.path());
        let consent = dir.path().join(CONSENT_FILE);
        let (renamed_tx, renamed_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        pause_after_rename(dir.path().join(STORE_DIR), pausing(renamed_tx, go_rx));
        let (publisher, _) = spawn_snapshot(&consent, &live);
        renamed_rx.recv().unwrap();

        // Renamed to its hash, not yet read-only: another instance checks
        // it, and waits rather than finding it unfinished.
        let (checker, checked) = spawn_snapshot(&consent, &live);
        assert!(checked.recv_timeout(Duration::from_millis(300)).is_err());
        go_tx.send(()).unwrap();
        let (hash, made) = publisher.join().unwrap().unwrap();
        let (found, at) = checker.join().unwrap().unwrap();
        assert_eq!((&found, &at), (&hash, &made));
        assert!(soundness(&at, &hash).is_ok());
    }

    #[test]
    fn a_publisher_that_loses_the_race_waits_for_the_winner_and_uses_its_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let live = package(dir.path());
        let consent = dir.path().join(CONSENT_FILE);
        let store = dir.path().join(STORE_DIR);
        // The loser pauses past its check for a snapshot to reuse, the
        // winner once it has renamed its copy.
        let (opened_tx, opened_rx) = mpsc::channel();
        let (loser_go_tx, loser_go_rx) = mpsc::channel();
        pause_after_open(store.clone(), pausing(opened_tx, loser_go_rx));
        let (renamed_tx, renamed_rx) = mpsc::channel();
        let (winner_go_tx, winner_go_rx) = mpsc::channel();
        pause_after_rename(store, pausing(renamed_tx, winner_go_rx));
        let (loser, lost) = spawn_snapshot(&consent, &live);
        opened_rx.recv().unwrap();
        let (winner, _) = spawn_snapshot(&consent, &live);
        renamed_rx.recv().unwrap();

        // The loser copies and publishes while the winner's snapshot isn't
        // read-only yet: it waits for the winner rather than refusing it.
        loser_go_tx.send(()).unwrap();
        assert!(lost.recv_timeout(Duration::from_millis(300)).is_err());
        winner_go_tx.send(()).unwrap();
        let (hash, made) = winner.join().unwrap().unwrap();
        let (found, at) = loser.join().unwrap().unwrap();
        assert_eq!((&found, &at), (&hash, &made));
        assert!(soundness(&at, &hash).is_ok());
    }

    /// The text of `errno`'s error, as a failure quotes it.
    fn cause(errno: i32) -> String {
        io::Error::from_raw_os_error(errno).to_string()
    }

    /// A staging lock that can't be taken, in the store beside `consent`:
    /// what a failure names it by.
    fn failing_staging_lock(consent: &Path) -> String {
        let store = consent.parent().unwrap().join(STORE_DIR);
        let lock = store.join(format!("{STAGING}{}-0{LOCK}", std::process::id()));
        fail_lock(lock.clone(), libc::ENOLCK);
        format!("lock {}: {}", lock.display(), cause(libc::ENOLCK))
    }

    /// A damaged snapshot of `live` in the store beside `consent`, whose
    /// lock can't be taken: what a failure names it by.
    fn failing_damaged_snapshot(consent: &Path, live: &Path) -> String {
        let (hash, made) = snapshot_alone(consent, live).unwrap();
        fs::set_permissions(made.join("server.sh"), fs::Permissions::from_mode(0o644)).unwrap();
        let lock = consent
            .parent()
            .unwrap()
            .join(STORE_DIR)
            .join(format!("{hash}{LOCK}"));
        fail_lock(lock.clone(), libc::ENOLCK);
        format!("lock {}: {}", lock.display(), cause(libc::ENOLCK))
    }

    #[test]
    fn a_staging_lock_that_cant_be_taken_is_named_with_its_cause() {
        let dir = tempfile::tempdir().unwrap();
        let live = package(dir.path());
        let consent = dir.path().join(CONSENT_FILE);
        let named = failing_staging_lock(&consent);
        let error = snapshot_alone(&consent, &live).unwrap_err();
        assert!(error.contains(&named), "{error}");
    }

    #[test]
    fn a_snapshot_lock_that_cant_be_taken_is_named_with_its_cause() {
        let dir = tempfile::tempdir().unwrap();
        let live = package(dir.path());
        let consent = dir.path().join(CONSENT_FILE);
        let named = failing_damaged_snapshot(&consent, &live);
        let error = snapshot_alone(&consent, &live).unwrap_err();
        assert!(error.contains(&named), "{error}");
    }

    #[test]
    fn a_walk_names_the_nested_path_it_failed_on() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("copy");
        for name in ["a", "b"] {
            fs::create_dir_all(root.join(name)).unwrap();
            fs::write(root.join(name).join("file"), "").unwrap();
        }
        // The first file visited takes the other directory away, so the walk
        // fails on it, listed but gone.
        let removed = Mutex::new(None);
        let error = walk(&root, PUBLISH, &mut |path, is_dir| {
            let mut removed = removed.lock().unwrap();
            if !is_dir && removed.is_none() {
                let here = path.parent().unwrap().file_name().unwrap();
                let other = if here == "a" { "b" } else { "a" };
                fs::remove_dir_all(root.join(other)).unwrap();
                *removed = Some(root.join(other));
            }
            Ok(())
        })
        .unwrap_err();
        let other = removed.lock().unwrap().clone().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        let message = error.to_string();
        assert!(
            message.starts_with(&format!("publish {}: ", other.display())),
            "{message}"
        );
    }

    /// Warn-level log lines, from every test in the process.
    static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Warnings;

    impl log::Log for Warnings {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }

        fn log(&self, record: &log::Record) {
            if record.level() == log::Level::Warn {
                WARNINGS.lock().unwrap().push(record.args().to_string());
            }
        }

        fn flush(&self) {}
    }

    /// Runs [`lock_failures_reach_the_warning_and_the_grant`] in a process
    /// of its own, so its logger is the one installed: a process has one.
    #[test]
    fn lock_failures_keep_their_cause() {
        let name = "lsp_consent::lsp_consent_snapshot::cause_and_race_tests::lock_failures_reach_the_warning_and_the_grant";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored", "--nocapture"])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!("{name}: {}\n{stdout}\n{stderr}", output.status);
        assert!(output.status.success() && stdout.contains("1 passed"));
    }

    /// A staging lock and a damaged snapshot's lock that can't be taken:
    /// each failure's lock file and cause reach the warning logged and the
    /// error a grant returns.
    #[gpui::test]
    #[ignore = "run by lock_failures_keep_their_cause, in a process of its own"]
    fn lock_failures_reach_the_warning_and_the_grant(cx: &mut TestAppContext) {
        log::set_logger(&Warnings).expect("the process's only logger");
        log::set_max_level(log::LevelFilter::Warn);
        let staging: fn(&Path, &Path) -> String = |consent, _| failing_staging_lock(consent);
        for failing in [staging, failing_damaged_snapshot] {
            let dir = tempfile::tempdir().unwrap();
            let live = package(dir.path());
            let consent = dir.path().join(CONSENT_FILE);
            let named = failing(&consent, &live);
            let server = ExtensionServer {
                extension_id: "acme.sh".into(),
                extension_name: "Sh".into(),
                extension_version: "1.0.0".into(),
                extension_license: "MIT".into(),
                extension_dir: live.clone(),
                spec: ServerSpec {
                    args: vec!["server.sh".into()],
                    languages: vec!["sh".into()],
                    ..ServerSpec::new("shls", "/bin/sh")
                },
            };
            cx.update(|cx| set_extension_consent_file(cx, consent.clone()));
            cx.update(|cx| set_extension_servers(cx, vec![server]));
            cx.run_until_parked();
            let asked = cx.update(|cx| pending_extension_consents(cx)).remove(0);
            assert_eq!(asked.invocation.package_hash, "incomplete");
            let error = cx
                .update(|cx| grant_extension_server(cx, &asked))
                .unwrap_err();
            let message = error.to_string();
            assert!(message.contains(&named), "{message}");
            let warnings = WARNINGS.lock().unwrap();
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains(&named) && warning.contains("shls")),
                "{warnings:?}"
            );
        }
    }
}

#[cfg(all(test, unix))]
mod list_tests {
    use std::{fs, path::Path};

    use super::{Named, Package};

    #[test]
    fn a_path_list_is_rebased_by_entry() {
        let snapshot = tempfile::tempdir().unwrap();
        fs::write(snapshot.path().join("a:b"), "one file").unwrap();
        let package = Package {
            live: Path::new("/live/ext"),
            snapshot: snapshot.path(),
            recorded: None,
        };
        let at = |name: &str| snapshot.path().join(name).display().to_string();
        let list = "/live/ext/a.jar:lib:/usr/b.jar:/live/ext/missing:/live/ext2/c.jar";
        let rebased = format!(
            "{}:lib:/usr/b.jar:{}:/live/ext2/c.jar",
            at("a.jar"),
            at("missing")
        );
        for (arg, bound) in [
            (list.to_owned(), rebased.clone()),
            (format!("--path={list}"), format!("--path={rebased}")),
            // Attached to its flag, the first entry is the flag's.
            (
                "-Xbootclasspath/a:/live/ext/a.jar".to_owned(),
                format!("-Xbootclasspath/a:{}", at("a.jar")),
            ),
            (
                "-I/live/ext/lib:/live/ext/x".to_owned(),
                format!("-I{}:{}", at("lib"), at("x")),
            ),
            (
                "mod=/live/ext/lib:/usr/x".to_owned(),
                format!("mod={}:/usr/x", at("lib")),
            ),
            // One path, whose name has the separator.
            ("/live/ext/a:b".to_owned(), at("a:b")),
            // None of the package's.
            ("/usr/a:lib".to_owned(), "/usr/a:lib".to_owned()),
        ] {
            assert!(!package.arg_unbound(&arg), "{arg}");
            assert_eq!(package.bind_arg(&arg), bound);
        }
        // An entry that climbs out of the package isn't left to run.
        let climbs = "/usr/lib:/live/ext/../ext/x";
        assert!(package.arg_unbound(climbs));
        assert!(package.arg_unbound(&format!("--path={climbs}")));
        assert!(package.text_unbound(climbs, Named::FlagValue));
    }
}
