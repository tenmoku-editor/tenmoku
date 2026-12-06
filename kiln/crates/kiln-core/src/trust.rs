// SPDX-License-Identifier: Apache-2.0

//! Workspace trust: which folders the user trusts with something that can
//! run a project's code, such as a language server or a build. Kept in user
//! state (`<state>/trust.toml`, see
//! [`AppPaths::trust_file`](crate::paths::AppPaths::trust_file)), never in a
//! project.
//!
//! Decisions are made per canonical folder and inherited: a folder's trust
//! is that of the nearest of it and its ancestors with a decision. A file
//! that can't be read, or isn't one this store writes, loads as empty, so
//! every folder is undecided, and is never overwritten.
//!
//! Folders are keyed by their location's text form ([`LocationKey`]): a
//! local folder by its canonical path, as before there were locations, so
//! a file written then loads unchanged, and a remote one by its URI, as
//! exact text: a URI isn't a path, so two that differ at all (by a `.`
//! segment, a doubled or trailing slash) are two folders. The file keeps
//! both in `[folders]`; a key written as a URI, `scheme://…`, is a remote
//! folder's, which no canonical local path is (it's absolute). A remote
//! folder inherits per host: its trust is that of the nearest of it and
//! its ancestors on its own host with a decision, an ancestor being the
//! URI cut back to a `/` of its path (`ssh://neon/home/me/src` for
//! `ssh://neon/home/me/src/app`, down to `ssh://neon/`), with its scheme
//! and host part as exact text. It never inherits from a local folder,
//! nor from another host's (`ssh://me@neon/…` and `ssh://neon:2222/…` are
//! other hosts than `ssh://neon/…`); nor does a local folder from a
//! remote one.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kiln_l10n::{tr, verbatim};

use crate::layout::LocationKey;
use crate::platform::fs::{create_private_dir, private};

/// Whether a folder is trusted to start language servers in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    Untrusted,
    /// Neither it nor an ancestor has a decision.
    Undecided,
}

/// The trust decisions, by canonical folder, and the file they're kept in.
#[derive(Clone, Debug, Default)]
pub struct TrustStore {
    /// Local folders' decisions, by canonical path, compared by components.
    folders: BTreeMap<PathBuf, bool>,
    /// Remote folders' decisions, by URI, compared as exact text.
    remote: BTreeMap<String, bool>,
    /// The file decisions are written to; `None` keeps them in memory.
    path: Option<PathBuf>,
    /// The file was there but couldn't be read or understood: it's never
    /// overwritten.
    bad: bool,
}

impl TrustStore {
    /// A store whose decisions last only as long as it does.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// The decisions in the file at `path`. A missing file gives an empty
    /// store, and nothing is created until the first [`set`](Self::set).
    /// One that can't be read, isn't TOML, or holds anything but a bool
    /// for a folder also gives an empty store, so every folder is
    /// undecided, and is left as it is.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let decisions = match fs::read_to_string(&path) {
            Ok(text) => parse(&text).or_else(|| {
                log::error!(
                    "{} isn't a trust file: every folder is untrusted \
                     until it's fixed or removed",
                    path.display()
                );
                None
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Decisions::default()),
            Err(error) => {
                log::error!(
                    "can't read {}: {error}; every folder is untrusted",
                    path.display()
                );
                None
            }
        };
        let bad = decisions.is_none();
        let (folders, remote) = decisions.unwrap_or_default();
        Self {
            folders,
            remote,
            path: Some(path),
            bad,
        }
    }

    /// A locked reload-apply-save of the file at `path`: takes an exclusive
    /// lock on `<path>.lock` (created, mode 0600, beside the file and never
    /// removed), [`load`](Self::load)s the file as it is now, runs `apply`
    /// on it, and [`save`](Self::save)s, holding the lock throughout. Two
    /// updates, in this process or another, never interleave, so
    /// neither writes over the other's decision with a stale snapshot.
    /// Blocks while another holds the lock.
    ///
    /// Errs if the lock can't be taken, or as `save` does (a bad file is
    /// left as it is).
    pub fn update(path: impl Into<PathBuf>, apply: impl FnOnce(&mut Self)) -> io::Result<()> {
        let path = path.into();
        locked(&path, || {
            let mut store = Self::load(path.clone());
            apply(&mut store);
            store.save()
        })?
    }

    /// The trust of canonical folder `folder`: the decision of the nearest
    /// of it and its ancestors that has one, by components (so `/ab` isn't
    /// under `/a`). No I/O.
    pub fn trust_of(&self, folder: &Path) -> Trust {
        let decision = (folder.ancestors()).find_map(|ancestor| self.folders.get(ancestor));
        trust(decision.copied())
    }

    /// The trust of the folder at `location`: a local one's as
    /// [`trust_of`](Self::trust_of) has it, and a remote one's the
    /// decision of the nearest of it and its ancestors on its own host that
    /// has one (see the module docs). No I/O.
    pub fn trust_of_location(&self, location: &LocationKey) -> Trust {
        match location {
            LocationKey::Local(folder) => self.trust_of(folder),
            LocationKey::Remote(uri) => {
                let decision = uri_ancestors(uri).find_map(|ancestor| self.remote.get(ancestor));
                trust(decision.copied())
            }
        }
    }

    /// Records whether canonical folder `folder` is trusted, in memory
    /// only. Its subfolders follow it, unless they have decisions of their
    /// own.
    pub fn decide(&mut self, folder: &Path, trusted: bool) {
        self.folders.insert(folder.to_owned(), trusted);
    }

    /// Records whether the folder at `location` is trusted, in memory
    /// only, as [`decide`](Self::decide) does.
    pub fn decide_location(&mut self, location: &LocationKey, trusted: bool) {
        match location {
            LocationKey::Local(folder) => self.decide(folder, trusted),
            LocationKey::Remote(uri) => {
                self.remote.insert(uri.clone(), trusted);
            }
        }
    }

    /// The decision made for canonical folder `folder` itself, not
    /// inherited from an ancestor, if there is one. No I/O.
    pub fn decided(&self, folder: &Path) -> Option<bool> {
        self.folders.get(folder).copied()
    }

    /// The decision made for the folder at `location` itself, if there is
    /// one. No I/O.
    pub fn decided_location(&self, location: &LocationKey) -> Option<bool> {
        match location {
            LocationKey::Local(folder) => self.decided(folder),
            LocationKey::Remote(uri) => self.remote.get(uri).copied(),
        }
    }

    /// [`decide`](Self::decide)s, then [`save`](Self::save)s.
    ///
    /// Errs, with the decision still made in memory, if `folder` isn't
    /// UTF-8 (it can't be a TOML key: the file is left as it was), or is
    /// written as a URI (which no canonical folder is), or if saving does.
    pub fn set(&mut self, folder: &Path, trusted: bool) -> io::Result<()> {
        self.set_location(&LocationKey::Local(folder.to_owned()), trusted)
    }

    /// [`decide_location`](Self::decide_location)s, then
    /// [`save`](Self::save)s, erring as [`set`](Self::set) does, and with
    /// `InvalidInput` for a remote key that isn't written as a URI or a
    /// local one that is: either would read back as the other kind, so
    /// the file is left as it was.
    pub fn set_location(&mut self, location: &LocationKey, trusted: bool) -> io::Result<()> {
        self.decide_location(location, trusted);
        let folder = Path::new(location.text());
        let uri = folder.to_str().is_some_and(is_uri);
        if self.path.is_some() && uri != location.is_remote() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if self.path.is_some() && folder.to_str().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr!(
                    "kiln-core-trust-not-utf8",
                    folder = folder.display().to_string()
                )
                .to_string(),
            ));
        }
        self.save()
    }

    /// Rewrites the file, if there is one, with every local decision whose
    /// folder is UTF-8 and not written as a URI, and every remote one
    /// whose key is a URI: through a temporary file in the same directory
    /// renamed over it, creating the directory (mode 0700) and the file
    /// (mode 0600) if need be. Errs, leaving the file as it was, if it
    /// loaded bad or the write fails.
    pub fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.bad {
            return Err(io::Error::other(
                tr!(
                    "kiln-core-trust-bad-file",
                    path = path.display().to_string()
                )
                .to_string(),
            ));
        }
        write(path, self.text().as_bytes())
    }

    /// The file's text: the header (`kiln-core-trust-file-header`, comment
    /// lines above the `[folders]` table) and a blank line, then each
    /// decision [`save`](Self::save) keeps.
    fn text(&self) -> String {
        let local = (self.folders.iter())
            .filter_map(|(folder, &trusted)| Some((folder.to_str()?, trusted)))
            .filter(|(folder, _)| !is_uri(folder));
        let remote = (self.remote.iter())
            .map(|(uri, &trusted)| (uri.as_str(), trusted))
            .filter(|(uri, _)| is_uri(uri));
        let folders: toml::Table = (local.chain(remote))
            .map(|(folder, trusted)| (folder.to_owned(), toml::Value::Boolean(trusted)))
            .collect();
        let mut table = toml::Table::new();
        table.insert("folders".into(), toml::Value::Table(folders));
        let body = toml::to_string(&table).unwrap_or_else(|_| verbatim!("[folders]\n").into());
        let header = tr!("kiln-core-trust-file-header");
        format!("{header}\n\n{body}")
    }
}

fn trust(decision: Option<bool>) -> Trust {
    match decision {
        Some(true) => Trust::Trusted,
        Some(false) => Trust::Untrusted,
        None => Trust::Undecided,
    }
}

/// `path`'s canonical form ([`fs::canonicalize`]), or `path` as given if
/// it has none (it's missing, say).
pub fn canonical(path: &Path) -> PathBuf {
    crate::platform::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Whether `text` is written as a URI, `scheme://…`: a scheme of a letter
/// then letters, digits, `+`, `-` and `.`, two at least (one would be a
/// Windows drive). A canonical local path never is.
fn is_uri(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once("://") else {
        return false;
    };
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && (scheme.bytes()).all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// `uri` and its ancestors on its own host, nearest first: `uri` cut back
/// to each `/` of its path in turn, the path's first `/` kept, so the last
/// is the host's root (`ssh://neon/`). The scheme and host part, up to
/// the path's first `/`, are never cut; a URI with no path has no
/// ancestors.
fn uri_ancestors(uri: &str) -> impl Iterator<Item = &str> {
    let path = (uri.find("://")).and_then(|scheme| Some(scheme + 3 + uri[scheme + 3..].find('/')?));
    let mut end = Some(uri.len());
    std::iter::from_fn(move || {
        let at = end?;
        end = path.filter(|&path| at > path + 1).map(|path| {
            let within = &uri[path + 1..at];
            path + 1 + within.rfind('/').unwrap_or(0)
        });
        Some(&uri[..at])
    })
}

/// A file's decisions: the local folders', and the remote ones'.
type Decisions = (BTreeMap<PathBuf, bool>, BTreeMap<String, bool>);

/// The decisions in `text`, or `None` if it isn't TOML or `[folders]`
/// holds anything but bools. A key written as a URI is a remote folder's.
fn parse(text: &str) -> Option<Decisions> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let mut decisions = Decisions::default();
    match table.get("folders") {
        None => {}
        Some(toml::Value::Table(folders)) => {
            for (folder, trusted) in folders {
                let trusted = trusted.as_bool()?;
                if is_uri(folder) {
                    decisions.1.insert(folder.clone(), trusted);
                } else {
                    decisions.0.insert(PathBuf::from(folder), trusted);
                }
            }
        }
        Some(_) => return None,
    }
    Some(decisions)
}

/// Runs `f` holding an exclusive lock on `<path>.lock` (created, mode
/// 0600, beside `path` and never removed), blocking while another, in this
/// process or another, holds it. Errs if the lock can't be taken.
pub(crate) fn locked<T>(path: &Path, f: impl FnOnce() -> T) -> io::Result<T> {
    let mut lock_name = path.file_name().unwrap_or_default().to_owned();
    lock_name.push(".lock");
    let lock_path = path.with_file_name(lock_name);
    create_dir(lock_path.parent().unwrap_or(Path::new(".")))?;
    let lock = private(
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
    )
    .open(&lock_path)?;
    lock.lock()?;
    // The lock is released when `lock` drops, after `f`.
    Ok(f())
}

/// Writes `contents` to `path` through a temporary file beside it, renamed
/// over it, creating the directory (mode 0700) and the file (mode 0600).
pub(crate) fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    create_dir(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = (|| {
        let mut file =
            private(fs::OpenOptions::new().write(true).create_new(true)).open(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Creates `dir` and its missing ancestors, mode 0700.
pub(crate) fn create_dir(dir: &Path) -> io::Result<()> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    create_private_dir(dir)
}
