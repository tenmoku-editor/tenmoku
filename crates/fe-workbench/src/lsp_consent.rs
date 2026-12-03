//! Consent for the language servers extensions contribute (extensions
//! record `docs/decisions/vmtnmkay62-extensions-and-plugins.md` §1, Q5).
//!
//! An extension's `[contributes.lsp.<name>]` names a program fastedit spawns
//! with the user's rights, outside any sandbox, so none starts until the
//! user consents to it:
//!
//! - **What's consented to.** A server's [`Invocation`]: the executable as
//!   the launcher would resolve it, its arguments, the environment it sets,
//!   the content of each file inside the extension's directory that its
//!   arguments (or its executable) name, and a hash of the whole installed
//!   package (every file under that directory), so a changed module those
//!   scripts import is a change too. What doesn't change what runs, its
//!   languages, settings, initialization options, root markers and
//!   readiness, isn't part of it.
//! - **Withheld until granted.** [`set_extension_servers`] works out each
//!   server's invocation off the main thread, then hands the managers
//!   ([`crate::extension_servers`]) only those whose invocation is the one
//!   granted. One with no decision, a declined one, or a granted one whose
//!   invocation changed, through an update or a hot reload, is
//!   [pending](pending_extension_consents) until [granted](grant_extension_server)
//!   or [declined](decline_extension_server).
//! - **A change asks again.** A granted server whose invocation changed
//!   keeps the spec it was handed, whole, so one running isn't restarted;
//!   in a later session, where none was handed, it gets its granted
//!   command, arguments and environment, only while that invocation, worked
//!   out again, is still the one granted (its executable resolves as it did,
//!   and every file it names reads as it did), and nothing otherwise.
//! - **Every launch is checked.** Each manager's launcher is a
//!   [`ConsentGate`]: a launch of an extension's server, whether a lazy
//!   start, a crash's restart or a new window's, runs only if its invocation,
//!   worked out again then, is the one granted, and runs the granted
//!   executable by its absolute path. Once the user grants a change, its
//!   last launch at each root that isn't running what's now granted, as it
//!   runs something else, was refused, failed or ended, is made again. Only
//!   the first extension's server of a name is handed, as the managers run
//!   only that one, so a launch is checked against its own grant alone.
//! - **Decisions persist** in [`CONSENT_FILE`] in the state directory
//!   ([`set_extension_consent_file`]): the last decision for each
//!   (canonical extension directory, server name), granted or declined, and
//!   the invocation it was for, written before the decision returns, under a
//!   lock and atomically, so two windows' or processes' writes both land. A
//!   declined invocation isn't asked about again until it changes.
//!
//! [`ExtensionConsent`] is a [`Global`] that changes with each of these, so
//! a view can follow it with `cx.observe_global::<ExtensionConsent>`.
//!
//! The file also keeps the decisions on what a project's task and launch
//! files run ([`crate::run_consent`]), by folder.
//!
//! The same file keeps the decisions on the language servers a project's
//! settings file runs ([`project`]): its `[lsp.servers.<name>]` command,
//! arguments and environment, its `lsp.python_environment`, and the content
//! of the workspace files those servers run. Settings are withheld before
//! they reach the manager, in the workbench's trusted settings: a
//! [`ConsentGate`] never sees a project file's spec that wasn't consented
//! to, so its no-grant branch launches only the user's and the built-ins'
//! specs, and specs the user consented to. The files can change with no
//! settings read, so the gate checks them at each launch, of either branch
//! ([`project::runs_consented_files`]), and refuses one that runs a changed
//! file. A consented project spec for an extension's server whose settings
//! make it find another executable than the grant's (a `PATH` in its
//! environment) runs that executable, for that root's manager alone
//! ([`project::approves`]); its arguments are still bound to the package's
//! snapshot.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    fs, io,
    io::Write as _,
    path::{Component, Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fe_lsp::{
    ExitInfo, LaunchCancel, LoginPath, ServerIo, ServerLauncher, ServerProcess, ServerSpec,
};
use gpui::{App, AppContext as _, Global, Task};
use kiln_core::platform::open_for_reading;
use kiln_l10n::{tr, verbatim};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use self::lsp_consent_snapshot::{Hold, Snapshots, link_escapes};
use crate::{lsp::hand_extension_servers, run_consent::FolderRecord};

#[path = "lsp_consent_snapshot.rs"]
mod lsp_consent_snapshot;
#[cfg(test)]
#[path = "lsp_consent_snapshot_tests.rs"]
mod lsp_consent_snapshot_tests;
#[path = "lsp_project_consent.rs"]
pub(crate) mod project;

/// The consent file's name in the state directory.
pub const CONSENT_FILE: &str = "extensions-lsp-consent.toml";

/// The consent file's header.
const HEADER: &str = "\
# The language servers your extensions contribute that you allowed or
# refused to start, each with exactly what it runs. Remove an entry to be
# asked again.

";

/// Executables that run whatever their arguments say, a script or `-e`
/// code, flagged as such ([`Invocation::runs_arbitrary_code`]).
const INTERPRETERS: &[&str] = &[
    "node", "nodejs", "python", "python2", "python3", "sh", "bash", "zsh", "fish", "dash", "ksh",
    "deno", "bun", "bunx", "npx", "uvx", "ruby", "perl", "php", "lua", "luajit", "pwsh", "java",
    "env",
];

/// A language server an extension contributes, as the host gives it to
/// [`set_extension_servers`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionServer {
    pub extension_id: String,
    /// The name people see.
    pub extension_name: String,
    /// As `major.minor.patch`.
    pub extension_version: String,
    /// Its SPDX expression.
    pub extension_license: String,
    /// The extension's directory, absolute.
    pub extension_dir: PathBuf,
    pub spec: ServerSpec,
}

/// What a server runs, which is what consent is given to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invocation {
    /// The absolute executable, as the launcher would resolve it; the
    /// command as written if it can't be.
    pub command: PathBuf,
    pub args: Vec<String>,
    /// The environment the server's spec sets, the last value of a name
    /// winning, as the launcher sets it.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// For each argument (or flag value, or the executable) that names a
    /// file inside the extension's directory, by that name as written: the
    /// file's SHA-256 in hex, then its canonical path, so a name pointed at
    /// another file is a change even if both files are named.
    #[serde(default)]
    pub script_hashes: BTreeMap<String, String>,
    /// A SHA-256 in hex over every file under the extension's directory
    /// (see [`package_hash`]), so a changed module a named script imports is
    /// a change too. Empty in a grant stored before this existed, which
    /// never equals a computed one: such a grant fails closed and asks again.
    /// [`PACKAGE_INCOMPLETE`] if the package couldn't be read whole: never
    /// granted, so it never matches a grant.
    #[serde(default)]
    pub package_hash: String,
}

impl Invocation {
    /// What `spec`, contributed by the extension in `extension_dir`, runs:
    /// `resolved_command`, else its command as written; its arguments and
    /// environment; and the hash of each file inside `extension_dir` an
    /// argument names, absolute or relative to the directory, alone or as
    /// the value of a `--flag=value`. Reads those files, so call it off the
    /// main thread.
    pub fn of(spec: &ServerSpec, extension_dir: &Path, resolved_command: Option<&Path>) -> Self {
        let command = resolved_command.unwrap_or(&spec.command).to_owned();
        match dunce::canonicalize(extension_dir) {
            Ok(dir) => Self::read_from(spec, command, &dir, &dir, package_hash(&dir)),
            Err(_) => Self::read_from(
                spec,
                command,
                extension_dir,
                extension_dir,
                PACKAGE_INCOMPLETE.to_owned(),
            ),
        }
    }

    /// What `spec` runs, as [`Invocation::of`] works it out, but reading the
    /// files its arguments name, and the package's hash `package`, from
    /// `read`, a copy of the canonical `live` directory (a snapshot).
    fn read_from(
        spec: &ServerSpec,
        command: PathBuf,
        live: &Path,
        read: &Path,
        package: String,
    ) -> Self {
        let mut script_hashes = BTreeMap::new();
        let named = spec.args.iter().flat_map(|arg| {
            let value = arg
                .strip_prefix('-')
                .and_then(|flag| flag.split_once('='))
                .map(|(_, value)| value);
            std::iter::once(arg.as_str()).chain(value)
        });
        let command_name = command.to_string_lossy();
        let names = named
            .filter(|name| !name.is_empty())
            .chain(command.is_absolute().then_some(command_name.as_ref()));
        for name in names {
            // Resolved in the copy read from, never the live directory, so
            // what's recorded is what that copy holds.
            let Some(rel) = spelling_in_package(live, read, name) else {
                continue;
            };
            let resolved = dunce::canonicalize(under(read, &rel))
                .ok()
                .and_then(|file| Some((file.strip_prefix(read).ok()?.to_owned(), file)));
            let Some((inner, file)) = resolved else {
                // A name through an absolute alias of the package that
                // doesn't resolve in the copy (`alias/missing/../x`) is
                // bound by its in-package spelling, so a launch reads the
                // snapshot even once the live package grows what it names.
                // One whose spelling leaves the package (and may come back
                // in) can't be rebased: it's recorded to refuse the launch.
                if Path::new(name).is_absolute() && !Path::new(name).starts_with(live) {
                    let mut value;
                    if stays_inside(&rel) {
                        value = format!("{UNRESOLVED}{}", verbatim!(" "));
                        value.push_str(&under(live, &rel).to_string_lossy());
                        value.push(SPELLING);
                        value.push_str(&rel.to_string_lossy());
                    } else {
                        value = REFUSED.to_owned();
                        value.push(' ');
                        value.push_str(name);
                    }
                    script_hashes.insert(name.to_owned(), value);
                }
                continue;
            };
            // A directory is bound like a file (its contents are in the
            // package's hash), so a launch never names the live one.
            let hash = if file.is_dir() {
                DIRECTORY.to_owned()
            } else if file.is_file() {
                hash_file(&file).unwrap_or_else(|| "unreadable".to_owned())
            } else {
                continue;
            };
            let path = under(live, &inner).to_string_lossy().into_owned();
            let mut value = format!("{hash} {path}");
            // A launch runs the file by the spelling it was named by, so
            // a script finds what's beside its own path; only recorded when
            // it differs from the canonical one.
            if rel != inner {
                value.push(SPELLING);
                value.push_str(&rel.to_string_lossy());
            }
            script_hashes.insert(name.to_owned(), value);
        }
        Self {
            command,
            args: spec.args.clone(),
            env: spec.env.iter().cloned().collect(),
            script_hashes,
            package_hash: package,
        }
    }

    /// Whether the executable is an interpreter (`node`, `python3`, `sh`,
    /// `deno`…), which runs whatever its arguments say: a script, or code
    /// given with `-e`. A versioned name, such as `python3.12`, is one too.
    pub fn runs_arbitrary_code(&self) -> bool {
        let Some(name) = self.command.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let name = name.strip_suffix(".exe").unwrap_or(name);
        let unversioned =
            name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
        INTERPRETERS.contains(&name) || INTERPRETERS.contains(&unversioned)
    }
}

/// What [`package_hash`] is when it couldn't read the whole package. It
/// never equals a granted hash (a grant of it is refused, and a stored
/// grant has either a real hash or none), so a server whose package can't
/// be read completely is neither started nor matched to a grant.
pub(crate) const PACKAGE_INCOMPLETE: &str = "incomplete";

/// The most entries (files, directories and symlinks alike), and bytes of
/// content, [`package_hash`] reads. A package beyond either is [incomplete](PACKAGE_INCOMPLETE), not hashed by
/// size and time: consent is never given on less than the content.
pub const PACKAGE_MAX_FILES: usize = 200_000;
const PACKAGE_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The most content one file may have: the reload watcher reads a listed
/// file whole to hash it, so a bigger one is neither listed there nor
/// consented to ([incomplete](PACKAGE_INCOMPLETE)).
pub const PACKAGE_MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// `name` as bytes, losslessly: the platform's own encoding, so two names
/// that differ only in invalid UTF-8 differ.
fn os_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        name.as_bytes().to_vec()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        name.encode_wide().flat_map(u16::to_le_bytes).collect()
    }
    #[cfg(not(any(unix, windows)))]
    {
        name.to_string_lossy().into_owned().into_bytes()
    }
}

/// A SHA-256 in hex over everything under the canonical directory `dir`:
/// each entry's relative path (sorted, by its native bytes) and, for a
/// file, its whole content and execute bits, so an added, removed, renamed or changed file
/// changes it. `node_modules` and the like are included, as they run too.
/// A symlink is never followed: its target's bytes are hashed, so one
/// pointing out of `dir` can't pull in anything outside, and a loop can't
/// hang the walk ([`workspace_tree_hash`] follows some).
/// [`PACKAGE_INCOMPLETE`] if anything can't be read, or the package is past
/// [`PACKAGE_MAX_FILES`] or [`PACKAGE_MAX_BYTES`]. Reads the whole package:
/// call it off the main thread.
pub(crate) fn package_hash(dir: &Path) -> String {
    package_hash_limited(
        dir,
        PACKAGE_MAX_FILES,
        PACKAGE_MAX_BYTES,
        PACKAGE_MAX_FILE_BYTES,
    )
}

/// [`package_hash`] with the limits given, for tests to reach them.
pub(crate) fn package_hash_limited(
    dir: &Path,
    max_entries: usize,
    max_bytes: u64,
    max_file_bytes: u64,
) -> String {
    package_hash_of(dir, &Walk::PACKAGE, max_entries, max_bytes, max_file_bytes)
        .unwrap_or_else(|_| PACKAGE_INCOMPLETE.to_owned())
}

/// What a walk of a tree reads beside what [`package_hash`] does.
struct Walk<'a> {
    /// Each directory of this name is left out, and what's under it.
    skip: Option<&'a str>,
    /// Whether to read, too, what a symlink resolving to this path leads
    /// to; `None` reads no link's.
    follow: Option<&'a dyn Fn(&Path) -> bool>,
}

impl Walk<'_> {
    /// A package's: everything under it, and nothing a link leads to.
    const PACKAGE: Self = Self {
        skip: None,
        follow: None,
    };
}

/// [`package_hash`] of the canonical directory `dir` as what runs it sees
/// it: where each symlink resolves to is hashed too, and, for one `follow`
/// takes, the content there, each directory walked once however many links
/// lead to it. Each directory named `skip` is left out, and what's under it:
/// one a run writes to, such as `__pycache__`.
pub(crate) fn workspace_tree_hash(
    dir: &Path,
    skip: &str,
    follow: &dyn Fn(&Path) -> bool,
) -> String {
    let walk = Walk {
        skip: Some(skip),
        follow: Some(follow),
    };
    package_hash_of(
        dir,
        &walk,
        PACKAGE_MAX_FILES,
        PACKAGE_MAX_BYTES,
        PACKAGE_MAX_FILE_BYTES,
    )
    .unwrap_or_else(|_| PACKAGE_INCOMPLETE.to_owned())
}

/// [`package_hash`], or why the package can't be read whole: the path and
/// what stopped the walk there.
pub(crate) fn package_hash_or_why(dir: &Path) -> io::Result<String> {
    package_hash_of(
        dir,
        &Walk::PACKAGE,
        PACKAGE_MAX_FILES,
        PACKAGE_MAX_BYTES,
        PACKAGE_MAX_FILE_BYTES,
    )
}

/// `error` on `path`, as an error naming the path; its kind kept.
pub(crate) fn on_path(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{}{}{error}", path.display(), verbatim!(": ")),
    )
}

fn package_hash_of(
    dir: &Path,
    walk: &Walk<'_>,
    max_entries: usize,
    max_bytes: u64,
    max_file_bytes: u64,
) -> io::Result<String> {
    let past = |path: &Path, limit: &str| on_path(path, io::Error::other(limit.to_owned()));
    let mut hasher = Sha256::new();
    let (mut seen, mut bytes) = (0usize, 0u64);
    let mut stack = vec![(dir.to_path_buf(), PathBuf::new())];
    // The directories links led to, so a loop of links ends.
    let mut followed = HashSet::from([dir.to_path_buf()]);
    while let Some((path, rel)) = stack.pop() {
        let mut entries = fs::read_dir(&path)
            .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
            .map_err(|error| on_path(&path, error))?;
        entries.sort_by_key(|entry| os_bytes(&entry.file_name()));
        // Pushed in reverse so the walk visits them in sorted order.
        let mut subdirs = Vec::new();
        for entry in entries {
            // Every entry counts, as the reload watcher counts them, so a
            // package it truncates is one that's refused here.
            seen += 1;
            if seen > max_entries {
                return Err(past(
                    &path,
                    verbatim!("past the most entries a package may have"),
                ));
            }
            let mut at = entry.path();
            let rel = rel.join(entry.file_name());
            let rel_bytes = os_bytes(rel.as_os_str());
            let mut meta = fs::symlink_metadata(&at).map_err(|error| on_path(&at, error))?;
            let skipped = walk.skip.is_some_and(|skip| entry.file_name() == skip);
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&at).map_err(|error| on_path(&at, error))?;
                feed(
                    &mut hasher,
                    b'l',
                    &[&rel_bytes, &os_bytes(target.as_os_str())],
                );
                // One that resolves to nothing has no more to read.
                let Some(follow) = walk.follow else {
                    continue;
                };
                let Ok(real) = dunce::canonicalize(&at) else {
                    continue;
                };
                feed(
                    &mut hasher,
                    b'r',
                    &[&rel_bytes, &os_bytes(real.as_os_str())],
                );
                if !follow(&real) {
                    continue;
                }
                meta = fs::metadata(&real).map_err(|error| on_path(&real, error))?;
                at = real;
                // Only a directory that's walked counts as followed: one
                // left out here is still read through another link to it.
                if meta.is_dir() && (skipped || !followed.insert(at.clone())) {
                    continue;
                }
            }
            let kind = meta.file_type();
            if kind.is_dir() {
                if skipped {
                    continue;
                }
                feed(&mut hasher, b'd', &[&rel_bytes]);
                subdirs.push((at, rel));
            } else if kind.is_file() {
                bytes = bytes.saturating_add(meta.len());
                if meta.len() > max_file_bytes {
                    return Err(past(
                        &at,
                        verbatim!("past the most bytes a package's file may have"),
                    ));
                }
                if bytes > max_bytes {
                    return Err(past(
                        &at,
                        verbatim!("past the most bytes a package may have"),
                    ));
                }
                let hash = hash_file_or_why(&at).map_err(|error| on_path(&at, error))?;
                feed(
                    &mut hasher,
                    b'f',
                    &[&rel_bytes, hash.as_bytes(), &[execute_bits(&meta)]],
                );
            } else {
                // A socket, device or the like: not something to grant.
                return Err(past(&at, verbatim!("not a file, directory or symlink")));
            }
        }
        stack.extend(subdirs.into_iter().rev());
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// The execute bits of a file (user, group, other), which decide whether it
/// can be run; the write bits aren't part of what's hashed, as a snapshot's
/// are removed. None off Unix.
fn execute_bits(meta: &fs::Metadata) -> u8 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        (meta.permissions().mode() & 0o111) as u8
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

/// Feeds `hasher` one entry: a tag byte, then each part length-prefixed, so
/// no two entries run together.
fn feed(hasher: &mut Sha256, tag: u8, parts: &[&[u8]]) {
    hasher.update([tag]);
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
}

/// Separates, in a [`Invocation::script_hashes`] value, the canonical path
/// from the in-package spelling a launch binds.
const SPELLING: char = '\0';

/// What a directory a launch names has in place of a file's hash.
pub(crate) const DIRECTORY: &str = "directory";

/// What a name through an alias of the package that resolved to nothing at
/// evaluation has in place of a file's hash: only its spelling is bound.
pub(crate) const UNRESOLVED: &str = "unresolved";

/// What a name through an alias of the package whose spelling leaves it, and
/// can't be rebased into a snapshot, has in place of a hash: a launch naming
/// it is refused.
pub(crate) const REFUSED: &str = "refused";

/// The components of `rel`, a path relative to the package: `.` dropped, and
/// each `..` kept, unless `collapses` says the names so far can lose their
/// last one. Empty for the package's root. `None` if `rel` isn't relative.
fn spell(rel: &Path, collapses: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut spelled = PathBuf::new();
    for part in rel.components() {
        match part {
            Component::Normal(part) => spelled.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if spelled.file_name().is_some() && collapses(&spelled) {
                    spelled.pop();
                } else {
                    spelled.push("..");
                }
            }
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    Some(spelled)
}

/// Whether the relative path `rel` stays inside the directory it starts in,
/// going by its spelling alone.
fn stays_inside(rel: &Path) -> bool {
    rel.components()
        .try_fold(0_usize, |depth, part| match part {
            Component::ParentDir => depth.checked_sub(1),
            _ => Some(depth + 1),
        })
        .is_some()
}

/// `rel` under `base`; `base` itself, with no trailing separator, if `rel`
/// is empty.
fn under(base: &Path, rel: impl AsRef<Path>) -> PathBuf {
    let rel = rel.as_ref();
    if rel.as_os_str().is_empty() {
        base.to_owned()
    } else {
        base.join(rel)
    }
}

/// How `name` (an argument, a flag's value or the executable) is spelled
/// relative to the package in the canonical directory `live`; empty for its
/// root. An absolute path through another spelling of `live` is spelled from
/// the outermost ancestor that is `live`, and one through a link elsewhere
/// into the package by what it leads to. The caller resolves it inside the
/// package copy `read` and checks it stays there. Reads the live directory,
/// so only evaluation calls it (a launch binds what evaluation recorded).
fn spelling_in_package(live: &Path, read: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let joined = live.join(name);
    let target;
    let rel = if let Ok(rel) = joined.strip_prefix(live) {
        rel
    } else if let Some(alias) = joined
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .find(|ancestor| dunce::canonicalize(ancestor).is_ok_and(|real| real == live))
    {
        joined.strip_prefix(alias).ok()?
    } else {
        target = dunce::canonicalize(&joined).ok()?;
        target.strip_prefix(live).ok()?
    };
    // `..` is lexical only where the name before it is a real directory in
    // `read`: past a symlink it leaves the link's target, and a missing or
    // non-directory name can't be passed through at all.
    spell(rel, |so_far| is_real_dir(&under(read, so_far)))
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

/// The SHA-256 of the regular file at `path`, in hex: `None` for anything
/// else, or a file that can't be read. Never waits on a FIFO.
pub(crate) fn hash_file(path: &Path) -> Option<String> {
    hash_file_or_why(path).ok()
}

fn hash_file_or_why(path: &Path) -> io::Result<String> {
    // Without blocking, and checked once open: a file swapped for a FIFO
    // since it was looked at isn't waited on.
    let mut file = open_for_reading(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(verbatim!("not a regular file")));
    }
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// A server waiting for the user's decision.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingConsent {
    pub extension_id: String,
    pub extension_name: String,
    pub extension_version: String,
    pub extension_license: String,
    /// The extension's directory, canonical.
    pub extension_dir: PathBuf,
    /// The server's name.
    pub server: String,
    /// The languages it serves.
    pub languages: Vec<String>,
    /// What it would run.
    pub invocation: Invocation,
    /// What the user granted it before it changed, which is what runs, if
    /// anything does, until they decide.
    pub previous: Option<Invocation>,
    /// The user declined this very invocation: it isn't to be asked about
    /// again, only offered where the extensions are listed.
    pub declined: bool,
}

/// A decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Decision {
    Granted,
    Declined,
}

/// The last decision for one extension's server, and what it was for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// Canonical.
    pub(crate) extension_dir: PathBuf,
    pub(crate) server: String,
    pub(crate) decision: Decision,
    pub(crate) invocation: Invocation,
}

impl Entry {
    fn key(&self) -> Key {
        (self.extension_dir.clone(), self.server.clone())
    }
}

/// An extension's canonical directory and its server's name.
pub(crate) type Key = (PathBuf, String);

/// The consent file's contents.
#[derive(Default, Serialize, Deserialize)]
struct ConsentFile {
    #[serde(default)]
    server: Vec<Entry>,
    /// The project settings files whose servers were decided on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    project: Vec<ProjectRecord>,
    /// The folders whose tasks and launch configurations were decided on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folder: Vec<FolderRecord>,
}

/// What a project settings file's server runs, as the effective settings
/// have it: its command, arguments and environment, each as set, or unset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProjectInvocation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) env: Option<BTreeMap<String, String>>,
}

/// The last decision on one of a project file's servers, and what it was
/// for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProjectEntry {
    pub(crate) name: String,
    pub(crate) decision: Decision,
    pub(crate) invocation: ProjectInvocation,
}

/// The workspace files a server's launch runs, by path as named: each one's
/// content hash, then its canonical path.
pub(crate) type RunFiles = BTreeMap<String, String>;

/// The last decision on a project file's `lsp.python_environment`, and the
/// environment it was for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EnvironmentEntry {
    pub(crate) decision: Decision,
    pub(crate) environment: String,
}

/// The last decision on the workspace files a project's server runs, and
/// what they held.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FilesEntry {
    pub(crate) name: String,
    pub(crate) decision: Decision,
    #[serde(default)]
    pub(crate) files: RunFiles,
}

/// A project settings file, seen trusted, and the decisions on its servers.
/// Its being here at all says its servers were consented to when its folder
/// was trusted: one added after asks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProjectRecord {
    /// The project settings file, under its folder's canonical path.
    pub(crate) file: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) python_environment: Option<EnvironmentEntry>,
    #[serde(default)]
    pub(crate) server: Vec<ProjectEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) run: Vec<FilesEntry>,
}

impl ProjectRecord {
    /// This, with each decision `later` holds over this one's on the same
    /// thing.
    pub(crate) fn lay_over(&mut self, later: ProjectRecord) {
        if later.python_environment.is_some() {
            self.python_environment = later.python_environment;
        }
        for entry in later.server {
            self.server.retain(|old| old.name != entry.name);
            self.server.push(entry);
        }
        self.server.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in later.run {
            self.run.retain(|old| old.name != entry.name);
            self.run.push(entry);
        }
        self.run.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// The consent file at a path.
pub(crate) struct ConsentStore {
    path: PathBuf,
}

impl ConsentStore {
    pub(crate) fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The decisions in the file: none if it's missing, or, with a warning,
    /// if it can't be read.
    pub(crate) fn load(&self) -> BTreeMap<Key, Entry> {
        self.read().unwrap_or_else(|error| {
            log::warn!("{error}; asking about extensions' language servers again");
            BTreeMap::new()
        })
    }

    /// The decisions in the file, none if it's missing; why if it can't be
    /// read or parsed.
    pub(crate) fn read(&self) -> Result<BTreeMap<Key, Entry>, String> {
        Ok(self
            .read_file()?
            .server
            .into_iter()
            .map(|entry| (entry.key(), entry))
            .collect())
    }

    /// Why the file can't be read: `error`.
    fn unreadable(&self, error: &dyn std::fmt::Display) -> String {
        tr!(
            "workbench-extensions-lsp-consent-unreadable",
            path = self.path.display().to_string(),
            error = error.to_string()
        )
        .into()
    }

    /// Records `entry` over its server's last, keeping every other entry,
    /// another writer's too: the file is read again and written under a
    /// lock, through a temporary file renamed over it.
    pub(crate) fn record(&self, entry: Entry) -> io::Result<()> {
        self.update(|file| {
            let mut entries: BTreeMap<Key, Entry> = std::mem::take(&mut file.server)
                .into_iter()
                .map(|entry| (entry.key(), entry))
                .collect();
            entries.insert(entry.key(), entry);
            file.server = entries.into_values().collect();
        })
    }

    /// The record of the project settings file `project`: `None` if it has
    /// none; why if the file can't be read or parsed.
    pub(crate) fn project(&self, project: &Path) -> Result<Option<ProjectRecord>, String> {
        Ok(self
            .read_file()?
            .project
            .into_iter()
            .find(|record| record.file == project))
    }

    /// Lays the decisions `changes` holds over its project settings file's
    /// record ([`ProjectRecord::lay_over`]), making the record if there's
    /// none (even with no decisions), and keeping everything else, as
    /// [`ConsentStore::record`] does.
    pub(crate) fn record_project(&self, changes: ProjectRecord) -> io::Result<()> {
        self.update(|file| {
            let at = match file
                .project
                .iter()
                .position(|record| record.file == changes.file)
            {
                Some(at) => at,
                None => {
                    file.project.push(ProjectRecord {
                        file: changes.file.clone(),
                        ..ProjectRecord::default()
                    });
                    file.project.len() - 1
                }
            };
            file.project[at].lay_over(changes);
        })
    }

    /// Removes the records of the project settings files `forget` picks, as
    /// [`ConsentStore::record`] writes; writes nothing if there are none.
    pub(crate) fn forget_projects(&self, forget: impl Fn(&Path) -> bool) -> io::Result<()> {
        if !self
            .read_file()
            .is_ok_and(|file| file.project.iter().any(|record| forget(&record.file)))
        {
            return Ok(());
        }
        self.update(|file| file.project.retain(|record| !forget(&record.file)))
    }

    /// The record of the canonical `folder`'s tasks and launch
    /// configurations: `None` if it has none; why if the file can't be read
    /// or parsed.
    pub(crate) fn folder(&self, folder: &Path) -> Result<Option<FolderRecord>, String> {
        Ok(self
            .read_file()?
            .folder
            .into_iter()
            .find(|record| record.folder == folder))
    }

    /// Makes `first` its folder's record unless there's one by now, as
    /// [`ConsentStore::record`] writes: returns the folder's record.
    pub(crate) fn first_folder(&self, first: FolderRecord) -> io::Result<FolderRecord> {
        let mut kept = first.clone();
        self.update(|file| {
            match file
                .folder
                .iter()
                .find(|record| record.folder == first.folder)
            {
                Some(record) => kept = record.clone(),
                None => file.folder.push(first),
            }
        })?;
        Ok(kept)
    }

    /// Lays the decisions `changes` holds over its folder's record
    /// ([`FolderRecord::lay_over`]), making the record if there's none, as
    /// [`ConsentStore::record`] writes.
    pub(crate) fn record_folder(&self, changes: FolderRecord) -> io::Result<()> {
        self.update(|file| {
            let at = match file
                .folder
                .iter()
                .position(|record| record.folder == changes.folder)
            {
                Some(at) => at,
                None => {
                    file.folder.push(FolderRecord {
                        folder: changes.folder.clone(),
                        ..FolderRecord::default()
                    });
                    file.folder.len() - 1
                }
            };
            file.folder[at].lay_over(changes);
        })
    }

    /// Removes the records of the folders `forget` picks, as
    /// [`ConsentStore::record`] writes; writes nothing if there are none.
    pub(crate) fn forget_folders(&self, forget: impl Fn(&Path) -> bool) -> io::Result<()> {
        if !self
            .read_file()
            .is_ok_and(|file| file.folder.iter().any(|record| forget(&record.folder)))
        {
            return Ok(());
        }
        self.update(|file| file.folder.retain(|record| !forget(&record.folder)))
    }

    /// The whole file, empty if it's missing; why if it can't be read or
    /// parsed.
    fn read_file(&self) -> Result<ConsentFile, String> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ConsentFile::default());
            }
            Err(error) => return Err(self.unreadable(&error)),
        };
        toml::from_str(&text).map_err(|error| self.unreadable(&error))
    }

    /// Changes the file with `change`, under a lock, read again first, then
    /// written through a temporary file renamed over it. A file that's
    /// there but can't be read is left as it is, and why is returned:
    /// writing over it would lose the project files' records, and a
    /// project file with none consents to whatever it runs.
    fn update(&self, change: impl FnOnce(&mut ConsentFile)) -> io::Result<()> {
        locked(&self.path, || {
            let mut file = self.read_file().map_err(io::Error::other)?;
            change(&mut file);
            file.project.sort_by(|a, b| a.file.cmp(&b.file));
            file.folder.sort_by(|a, b| a.folder.cmp(&b.folder));
            let text = toml::to_string(&file).map_err(io::Error::other)?;
            write(&self.path, format!("{HEADER}{text}").as_bytes())
        })?
    }
}

/// Runs `f` holding an exclusive lock on `<path>.lock`, made beside `path`
/// and never removed, blocking while another, in this process or another,
/// holds it.
fn locked<T>(path: &Path, f: impl FnOnce() -> T) -> io::Result<T> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".lock");
    let lock_path = path.with_file_name(name);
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
    // Released when `lock` drops, after `f`.
    Ok(f())
}

/// Writes `contents` to `path` through a temporary file beside it, renamed
/// over it.
fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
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

/// Creates `dir` and its missing ancestors, the new ones only the user's.
fn create_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// `options` making a file only the user may read and write.
fn private(options: &mut fs::OpenOptions) -> &mut fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// A server as last worked out off the main thread.
#[derive(Clone)]
struct Evaluated {
    server: ExtensionServer,
    invocation: Invocation,
    /// Why its package couldn't be snapshotted, when it couldn't: the step,
    /// the path and the error, as logged.
    unsnapshotted: Option<String>,
}

impl Evaluated {
    fn key(&self) -> Key {
        (
            self.server.extension_dir.clone(),
            self.server.spec.name.clone(),
        )
    }
}

/// What an evaluation found.
struct Evaluation {
    servers: Vec<Evaluated>,
    /// The file's decisions.
    entries: BTreeMap<Key, Entry>,
    /// For each server whose granted invocation differs from its own,
    /// whether that granted invocation, worked out again from its command,
    /// arguments and environment as they'd run now, is still the one
    /// granted: its executable resolves as it did and every file it names
    /// reads as it did.
    intact: HashMap<Key, (Invocation, bool)>,
}

/// An extension's server as handed to the managers: what a launch of its
/// spec must run ([`ConsentGate`]).
#[derive(Clone, Debug)]
pub(crate) struct Grant {
    spec: ServerSpec,
    /// The extension's canonical directory.
    dir: PathBuf,
    invocation: Invocation,
}

/// The grant for each server handed to the managers, by server name: one
/// each, the first extension's to contribute that name, as the managers
/// use only that one. Shared with every manager's [`ConsentGate`].
type Grants = Arc<Mutex<HashMap<String, Grant>>>;

/// The extensions' servers, the user's decisions on them, and which are
/// handed to the managers and which wait. Changes with each, so a view can
/// observe it.
#[derive(Default)]
pub struct ExtensionConsent {
    file: Option<PathBuf>,
    /// As the host last gave them.
    servers: Vec<ExtensionServer>,
    evaluated: Vec<Evaluated>,
    /// The file's decisions as the last evaluation read them.
    entries: BTreeMap<Key, Entry>,
    /// This session's decisions, over the file's.
    decided: BTreeMap<Key, Entry>,
    intact: HashMap<Key, (Invocation, bool)>,
    /// What each server was last handed to the managers as, with the
    /// invocation granted for it.
    handed: HashMap<Key, (Invocation, ServerSpec)>,
    grants: Grants,
    snapshots: Snapshots,
    pending: Vec<PendingConsent>,
    evaluating: Option<Task<()>>,
    /// What a [`ConsentGate`] tells when a launch finds what it would run
    /// changed, or was decided under a grant since replaced, so the
    /// servers are worked out again, and handed with their restarts.
    wake: Option<async_channel::Sender<()>>,
    _woken: Option<Task<()>>,
}

impl Global for ExtensionConsent {}

/// Has extensions' servers' decisions read from and written to `path`
/// (`<state dir>/`[`CONSENT_FILE`]). Without it, decisions last only for
/// the session. The servers already given are worked out again.
pub fn set_extension_consent_file(cx: &mut App, path: PathBuf) {
    let state = cx.default_global::<ExtensionConsent>();
    state.file = Some(path);
    state.decided.clear();
    project::reset(cx);
    evaluate(cx);
}

/// The consent file decisions are read from and written to, if there's one
/// ([`set_extension_consent_file`]).
pub(crate) fn consent_file(cx: &App) -> Option<PathBuf> {
    cx.try_global::<ExtensionConsent>()?.file.clone()
}

/// The language servers extensions contribute, in extension order. Each
/// one's [`Invocation`] is worked out off the main thread; then the
/// managers get only those the user granted that invocation to, plus, for
/// one whose invocation changed since its grant, what was granted, and the
/// rest are [pending](pending_extension_consents). Not to be called while a
/// workbench is being updated.
pub fn set_extension_servers(cx: &mut App, servers: Vec<ExtensionServer>) {
    cx.default_global::<ExtensionConsent>().servers = servers;
    evaluate(cx);
}

/// The servers waiting for the user's decision, in extension order; one
/// [declined](PendingConsent::declined) isn't to be asked about again.
pub fn pending_extension_consents(cx: &App) -> Vec<PendingConsent> {
    cx.try_global::<ExtensionConsent>()
        .map(|state| state.pending.clone())
        .unwrap_or_default()
}

/// An extension's server the user granted what it runs now: by its
/// extension's canonical directory and its name, the invocation granted,
/// and whether the managers have it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GrantedServer {
    pub(crate) key: Key,
    pub(crate) invocation: Invocation,
    /// Not when an earlier extension has a server of its name, which the
    /// managers run instead.
    pub(crate) running: bool,
}

/// The servers granted what they'd run now, in extension order, as last
/// evaluated: one whose invocation changed since is
/// [pending](pending_extension_consents) instead.
pub(crate) fn granted_extension_servers(cx: &App) -> Vec<GrantedServer> {
    let Some(state) = cx.try_global::<ExtensionConsent>() else {
        return Vec::new();
    };
    let mut granted = Vec::new();
    for evaluated in &state.evaluated {
        let key = evaluated.key();
        let entry = state.decided.get(&key).or_else(|| state.entries.get(&key));
        let Some(entry) = entry.filter(|entry| {
            entry.decision == Decision::Granted && entry.invocation == evaluated.invocation
        }) else {
            continue;
        };
        granted.push(GrantedServer {
            running: state.handed.contains_key(&key),
            invocation: entry.invocation.clone(),
            key,
        });
    }
    granted
}

/// The extension directory (canonical) and name of each server handed to the managers, which is
/// what runs now: one whose changed invocation awaits consent is still here, as its granted
/// invocation still runs, and one a same-named server of an earlier extension shadows is not.
pub(crate) fn running_extension_servers(cx: &App) -> Vec<Key> {
    let Some(state) = cx.try_global::<ExtensionConsent>() else {
        return Vec::new();
    };
    state.handed.keys().cloned().collect()
}

/// Lets `pending`'s server run exactly what it shows, from now on and in
/// later sessions, and starts it, restarting what ran before it. Each
/// launch checks it still runs that ([`ConsentGate`]). The decision is
/// written to the consent file before this returns, and holds for this
/// session even if that write fails, which is returned. One whose package
/// couldn't be snapshotted is refused with [`io::ErrorKind::InvalidData`],
/// the error saying why, as the evaluation logged it.
pub fn grant_extension_server(cx: &mut App, pending: &PendingConsent) -> io::Result<()> {
    if pending.invocation.package_hash == PACKAGE_INCOMPLETE {
        // The whole package couldn't be read: nothing complete to consent to.
        let key = (pending.extension_dir.clone(), pending.server.clone());
        let why = cx
            .try_global::<ExtensionConsent>()
            .and_then(|state| {
                state.evaluated.iter().find(|evaluated| {
                    evaluated.key() == key && evaluated.invocation == pending.invocation
                })
            })
            .and_then(|evaluated| evaluated.unsnapshotted.clone())
            .unwrap_or_else(|| verbatim!("the package can't be read whole").to_owned());
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{}{}{}{why}",
                verbatim!("can't snapshot the package of "),
                pending.extension_id,
                verbatim!(": ")
            ),
        ));
    }
    decide(cx, pending, Decision::Granted)
}

/// Keeps `pending`'s server from running what it shows, and from being
/// asked about again until that changes. What was granted it before stops.
/// Written as [`grant_extension_server`] writes.
pub fn decline_extension_server(cx: &mut App, pending: &PendingConsent) -> io::Result<()> {
    decide(cx, pending, Decision::Declined)
}

/// Records a decision on `pending`, in this session at once and in the
/// consent file before returning: on the main thread, as a quit right
/// after mustn't lose it (a lost decline would let a grant it replaced
/// start the server again). The file is small and its lock held only to
/// rewrite it. The servers are then worked out again, so a change made
/// while the user decided is asked about.
fn decide(cx: &mut App, pending: &PendingConsent, decision: Decision) -> io::Result<()> {
    let entry = Entry {
        extension_dir: pending.extension_dir.clone(),
        server: pending.server.clone(),
        decision,
        invocation: pending.invocation.clone(),
    };
    let state = cx.default_global::<ExtensionConsent>();
    state.decided.insert(entry.key(), entry.clone());
    let written = match &state.file {
        Some(file) => ConsentStore::new(file).record(entry).inspect_err(|error| {
            log::error!(
                "can't record the decision on {}'s language server {} in {}: {error}",
                pending.extension_id,
                pending.server,
                file.display()
            );
        }),
        None => Ok(()),
    };
    apply(cx);
    evaluate(cx);
    written
}

/// Works out the servers' invocations and reads the decisions off the main
/// thread, then [`apply`]s them, dropping an evaluation under way.
fn evaluate(cx: &mut App) {
    let state = cx.default_global::<ExtensionConsent>();
    let servers = state.servers.clone();
    let file = state.file.clone();
    let decided = state.decided.clone();
    let snapshots = state.snapshots.clone();
    let task = cx.spawn(async move |cx| {
        let evaluation = cx
            .background_spawn(async move { evaluation(servers, file, decided, snapshots) })
            .await;
        cx.update(|cx| {
            let state = cx.global_mut::<ExtensionConsent>();
            state.evaluated = evaluation.servers;
            state.entries = evaluation.entries;
            state.intact = evaluation.intact;
            apply(cx);
        });
    });
    cx.global_mut::<ExtensionConsent>().evaluating = Some(task);
}

/// What [`evaluate`] works out: blocking. Snapshots each server's package
/// (its invocation's package hash is the snapshot's), then collects the
/// snapshots nothing keeps.
fn evaluation(
    servers: Vec<ExtensionServer>,
    file: Option<PathBuf>,
    decided: BTreeMap<Key, Entry>,
    snapshots: Snapshots,
) -> Evaluation {
    let mut store = snapshots
        .begin(file.as_deref())
        .inspect_err(|error| log::warn!("no store for extension package snapshots: {error}"))
        .ok();
    let entries = file
        .map(|file| ConsentStore::new(file).load())
        .unwrap_or_default();
    let servers: Vec<Evaluated> = servers
        .into_iter()
        .map(|mut server| {
            if let Ok(dir) = dunce::canonicalize(&server.extension_dir) {
                server.extension_dir = dir;
            }
            let command = resolve_command(&server.spec);
            let snapshot = match store.as_mut() {
                Some(store) => store.snapshot(&server.extension_dir),
                None => Err(io::Error::other(verbatim!("no snapshot store"))),
            };
            let (invocation, unsnapshotted) = match snapshot {
                Ok((hash, snapshot)) => (
                    Invocation::read_from(
                        &server.spec,
                        command.unwrap_or_else(|| server.spec.command.clone()),
                        &server.extension_dir,
                        &snapshot,
                        hash,
                    ),
                    None,
                ),
                Err(error) => {
                    log::warn!(
                        "can't snapshot extension {}'s package for its language server {}: {error}",
                        server.extension_id,
                        server.spec.name
                    );
                    // Never granted, so it never runs.
                    let invocation = Invocation {
                        package_hash: PACKAGE_INCOMPLETE.to_owned(),
                        ..Invocation::of(&server.spec, &server.extension_dir, command.as_deref())
                    };
                    (invocation, Some(error.to_string()))
                }
            };
            Evaluated {
                server,
                invocation,
                unsnapshotted,
            }
        })
        .collect();
    let mut intact = HashMap::new();
    for server in &servers {
        let key = server.key();
        let entry = decided.get(&key).or_else(|| entries.get(&key));
        if let Some(entry) = entry
            && entry.decision == Decision::Granted
            && entry.invocation != server.invocation
        {
            let granted = entry.invocation.clone();
            let kept = granted_spec(&granted, &server.server.spec);
            // Still runs as granted: its snapshot is whole and its
            // executable resolves as it did.
            let same = store
                .as_mut()
                .is_some_and(|store| store.verified(&granted.package_hash).is_some())
                && resolve_command(&kept).unwrap_or_else(|| kept.command.clone())
                    == granted.command;
            intact.insert(key, (granted, same));
        }
    }
    let mut keep: HashSet<String> = servers
        .iter()
        .map(|server| server.invocation.package_hash.clone())
        .collect();
    keep.extend(
        decided
            .values()
            .chain(entries.values())
            .filter(|entry| entry.decision == Decision::Granted)
            .map(|entry| entry.invocation.package_hash.clone()),
    );
    if let Some(mut store) = store {
        store.keep(keep);
        store.collect();
    }
    Evaluation {
        servers,
        entries,
        intact,
    }
}

/// `spec` running `granted`'s command, arguments and environment.
fn granted_spec(granted: &Invocation, spec: &ServerSpec) -> ServerSpec {
    ServerSpec {
        command: granted.command.clone(),
        args: granted.args.clone(),
        env: granted.env.clone().into_iter().collect(),
        ..spec.clone()
    }
}

/// `spec`'s command as the launcher would run it: a bare name looked up on
/// the `PATH` its spec sets, else the login shell's; one with a `~` under
/// the home directory. `None` for a bare name not found. A relative one is
/// kept relative, as the launcher resolves it under the folder it starts
/// in. Blocking: may run the login shell.
fn resolve_command(spec: &ServerSpec) -> Option<PathBuf> {
    let spec_path = spec
        .env
        .iter()
        .rev()
        .find(|(name, _)| name == "PATH")
        .map(|(_, path)| OsString::from(path));
    // The tests don't run the user's login shell.
    if cfg!(test)
        && spec_path.is_none()
        && !spec.command.as_os_str().as_encoded_bytes().contains(&b'/')
    {
        return None;
    }
    LoginPath::system().resolve(&spec.command, spec_path.as_deref(), Path::new(""))
}

/// Hands the managers the servers the decisions allow, with their grants
/// first, so that every launch from then on is checked against them; and
/// lists the others as pending.
fn apply(cx: &mut App) {
    let state = cx.default_global::<ExtensionConsent>();
    let mut specs = Vec::new();
    let mut pending = Vec::new();
    let mut handed = HashMap::new();
    let mut grants: HashMap<String, Grant> = HashMap::new();
    for evaluated in &state.evaluated {
        let key = evaluated.key();
        let server = &evaluated.server;
        let entry = state.decided.get(&key).or_else(|| state.entries.get(&key));
        let ask = |previous: Option<Invocation>, declined: bool| PendingConsent {
            extension_id: server.extension_id.clone(),
            extension_name: server.extension_name.clone(),
            extension_version: server.extension_version.clone(),
            extension_license: server.extension_license.clone(),
            extension_dir: server.extension_dir.clone(),
            server: server.spec.name.clone(),
            languages: server.spec.languages.clone(),
            invocation: evaluated.invocation.clone(),
            previous,
            declined,
        };
        let spec = match entry {
            Some(entry) if entry.invocation == evaluated.invocation => match entry.decision {
                Decision::Granted => Some(server.spec.clone()),
                Decision::Declined => {
                    pending.push(ask(None, true));
                    None
                }
            },
            Some(entry) if entry.decision == Decision::Granted => {
                pending.push(ask(Some(entry.invocation.clone()), false));
                let granted = &entry.invocation;
                match state.handed.get(&key) {
                    // As handed, whole, so the manager restarts nothing
                    // until the user decides.
                    Some((invocation, spec)) if invocation == granted => Some(spec.clone()),
                    // Nothing of it was handed, so nothing of it runs: the
                    // granted invocation, if it can still run as granted.
                    _ => state
                        .intact
                        .get(&key)
                        .filter(|(checked, intact)| checked == granted && *intact)
                        .map(|_| granted_spec(granted, &server.spec)),
                }
            }
            _ => {
                pending.push(ask(None, false));
                None
            }
        };
        let Some(spec) = spec else {
            continue;
        };
        // The managers run only the first of a name, so that's the one its
        // launches are checked against; a later one isn't handed at all.
        if grants.contains_key(&spec.name) {
            log::warn!(
                "extension {}'s language server {} is ignored: an earlier extension has one \
                 of that name",
                server.extension_id,
                spec.name
            );
            continue;
        }
        let invocation = entry.expect("granted").invocation.clone();
        let grant = Grant {
            spec: spec.clone(),
            dir: server.extension_dir.clone(),
            invocation: invocation.clone(),
        };
        grants.insert(spec.name.clone(), grant);
        handed.insert(key, (invocation, spec.clone()));
        specs.push(spec);
    }
    state.handed = handed;
    state.pending = pending;
    *lock(&state.grants) = grants;
    hand_extension_servers(cx, specs);
    // Tells the views that follow the consents.
    gpui::BorrowAppContext::update_global::<ExtensionConsent, _>(cx, |_, _| {});
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A manager's launcher, wrapping the host's: a launch of an extension's
/// server, its spec as handed (by name, command and arguments), runs only
/// if what it would run now is the invocation granted it, worked out again
/// at each launch, so a lazy start, a crash's restart or a new window's
/// manager never runs a changed script or another executable. The
/// executable is bound to the one granted: the launcher gets its absolute
/// path, not a name to look up again. Any other launch, such as a
/// built-in's or one the user's settings define, passes through.
///
/// It keeps the last launch it checked of each server at each root,
/// whatever came of it (running, ended, refused or failed), with the grant
/// it was checked against, so that once the user grants a change, those
/// not running what's granted now are restarted ([`ConsentGate::stale`]).
/// A launch that finds what it would run changed, or that was checked
/// against a grant since replaced, wakes the app to work the servers out
/// again: the change is then asked about, and the launch restarted if
/// that's due.
pub(crate) struct ConsentGate {
    inner: Arc<dyn ServerLauncher>,
    grants: Grants,
    attempts: Arc<Mutex<Attempts>>,
    wake: async_channel::Sender<()>,
    snapshots: Snapshots,
    /// What trusted project files' servers were consented to run.
    project: project::Approved,
    /// The project settings file of the root its manager's settings are
    /// read from, if any: the only one whose consents it looks up.
    project_file: Option<PathBuf>,
}

/// The last launch checked of each server at each root.
#[derive(Default)]
struct Attempts {
    next: u64,
    last: HashMap<(String, PathBuf), Attempt>,
}

struct Attempt {
    /// Its own number, so an ended process only marks its own launch.
    id: u64,
    /// The invocation its server was granted as it was checked.
    granted: Invocation,
    /// What it runs, while it does.
    running: Option<Invocation>,
}

impl Attempt {
    /// Whether it's to be launched again under `grant`: it runs other than
    /// what's granted, or doesn't run and was checked against another
    /// grant.
    fn stale(&self, grant: &Invocation) -> bool {
        match &self.running {
            Some(running) => running != grant,
            None => &self.granted != grant,
        }
    }
}

impl ConsentGate {
    /// A gate over `inner`, checking against the app's grants.
    pub(crate) fn new(cx: &mut App, inner: Arc<dyn ServerLauncher>) -> Self {
        Self {
            inner,
            grants: cx.default_global::<ExtensionConsent>().grants.clone(),
            attempts: Arc::default(),
            wake: wake(cx),
            snapshots: cx.default_global::<ExtensionConsent>().snapshots.clone(),
            project: project::approved(cx),
            project_file: None,
        }
    }

    /// This gate, for a manager whose settings are read from the project
    /// settings file `file`: a consented project `PATH` for an extension's
    /// server ([`project::approves`]) holds for its launches.
    pub(crate) fn for_project(self, file: Option<PathBuf>) -> Self {
        Self {
            project_file: file,
            ..self
        }
    }

    /// Refuses a launch of `spec` at `root` that would run a workspace file
    /// other than as the user consented to, for a server whose files the
    /// project settings' consents cover ([`project::runs_consented_files`]).
    fn check_files(&self, spec: &ServerSpec, root: &Path) -> io::Result<()> {
        let consented = self
            .project_file
            .as_deref()
            .is_none_or(|file| project::runs_consented_files(&self.project, file, spec, root));
        if consented {
            return Ok(());
        }
        // Read again, the change is asked about.
        self.wake.try_send(()).ok();
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            tr!(
                "workbench-extensions-lsp-consent-files-changed",
                server = spec.name.as_str()
            )
            .to_string(),
        ))
    }

    /// The server and root of each last launch to make again under the
    /// grants as they are now ([`Attempt::stale`]). Each is taken as
    /// checked against those grants, not running, so it's given once.
    pub(crate) fn stale(&self) -> Vec<(String, PathBuf)> {
        let grants = lock(&self.grants);
        let mut attempts = lock(&self.attempts);
        let mut restart = Vec::new();
        for ((name, root), attempt) in attempts.last.iter_mut() {
            let Some(grant) = grants.get(name) else {
                continue;
            };
            if attempt.stale(&grant.invocation) {
                attempt.granted = grant.invocation.clone();
                attempt.running = None;
                restart.push((name.clone(), root.clone()));
            }
        }
        restart
    }

    /// Keeps a launch of `name` at `root`, checked against `granted`,
    /// running `running` if it launched; returns its number. Wakes the app
    /// if that grant has been replaced since. One whose server was stopped
    /// meanwhile (`cancel`) isn't kept: its replacement is the last launch,
    /// and a late record of the old one would have it restarted again.
    fn record(
        &self,
        name: &str,
        root: &Path,
        granted: Invocation,
        running: Option<Invocation>,
        cancel: &LaunchCancel,
    ) -> u64 {
        let replaced = lock(&self.grants)
            .get(name)
            .is_none_or(|grant| grant.invocation != granted);
        let id = {
            let mut attempts = lock(&self.attempts);
            // Checked holding the lock `stale` takes, so a server stopped
            // for its replacement is either kept before that restarts
            // things or not at all.
            if cancel.is_cancelled() {
                return 0;
            }
            attempts.next += 1;
            let id = attempts.next;
            let attempt = Attempt {
                id,
                granted,
                running,
            };
            attempts
                .last
                .insert((name.to_owned(), root.to_owned()), attempt);
            id
        };
        if replaced {
            self.wake.try_send(()).ok();
        }
        id
    }
}

/// The channel [`ConsentGate`]s wake the app through, listened to the
/// first time.
fn wake(cx: &mut App) -> async_channel::Sender<()> {
    if let Some(wake) = &cx.default_global::<ExtensionConsent>().wake {
        return wake.clone();
    }
    let (sender, woken) = async_channel::unbounded::<()>();
    let task = cx.spawn(async move |cx| {
        while woken.recv().await.is_ok() {
            while woken.try_recv().is_ok() {}
            cx.update(|cx| {
                project::read_refused(cx);
                evaluate(cx);
            });
        }
    });
    let state = cx.global_mut::<ExtensionConsent>();
    state.wake = Some(sender.clone());
    state._woken = Some(task);
    sender
}

impl ServerLauncher for ConsentGate {
    fn launch(
        &self,
        spec: &ServerSpec,
        root: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ServerIo> {
        let grant = lock(&self.grants)
            .get(&spec.name)
            .filter(|grant| grant.spec.command == spec.command && grant.spec.args == spec.args)
            .cloned();
        let Some(grant) = grant else {
            self.check_files(spec, root)?;
            return self.inner.launch(spec, root, cancel);
        };
        let granted_command = &grant.invocation.command;
        // The root's project settings give it another `PATH` to look its
        // executable up on than the grant's, as the user consented to: the
        // executable is the one found now, wherever it is, and the rest is
        // bound to the package's snapshot as ever. Settings that leave the
        // lookup as granted leave the executable bound as granted.
        let path = |spec: &ServerSpec| {
            spec.env
                .iter()
                .rev()
                .find(|(name, _)| name == "PATH")
                .map(|(_, path)| path.clone())
        };
        // A `PATH` it sets itself: settings that only drop the grant's (an
        // `env` table without one replaces the extension's) don't count.
        let overridden = path(spec).is_some()
            && path(spec) != path(&grant.spec)
            && self
                .project_file
                .as_deref()
                .is_some_and(|file| project::approves(&self.project, file, spec, &grant.spec));
        // An executable the package holds runs from its snapshot as granted,
        // whether or not the live one is still there to look up.
        let in_package =
            !overridden && granted_command.is_absolute() && granted_command.starts_with(&grant.dir);
        let resolved = if in_package {
            None
        } else {
            resolve_command(spec)
        };
        let refuse = |this: &Self, error: io::Error| {
            this.record(&spec.name, root, grant.invocation.clone(), None, cancel);
            // Worked out again, the change is asked about.
            this.wake.try_send(()).ok();
            Err(error)
        };
        // Any other executable resolves as it did when it was granted.
        if !in_package
            && !overridden
            && resolved.as_deref().unwrap_or(&spec.command) != granted_command
        {
            return refuse(
                self,
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    tr!(
                        "workbench-extensions-lsp-consent-changed-since",
                        server = spec.name.as_str()
                    )
                    .to_string(),
                ),
            );
        }
        // It runs from the snapshot of the package granted, held against
        // collection and hashed again, never the live directory.
        let Some(held) = self.snapshots.hold(&grant.invocation.package_hash) else {
            return refuse(
                self,
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    tr!(
                        "workbench-extensions-lsp-consent-snapshot-missing",
                        server = spec.name.as_str()
                    )
                    .to_string(),
                ),
            );
        };
        let command = if in_package {
            Some(granted_command.clone())
        } else {
            resolved.filter(|command| command.is_absolute())
        };
        let Some(command) = command else {
            self.record(&spec.name, root, grant.invocation, None, cancel);
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                tr!(
                    "workbench-extensions-lsp-consent-not-found",
                    command = spec.command.display().to_string()
                )
                .to_string(),
            ));
        };
        let flag_value = |arg: &'_ str| {
            arg.strip_prefix('-')
                .and_then(|flag| flag.split_once('='))
                .map(|(_, value)| value.to_owned())
        };
        // Fails closed: nothing that names the live package is run.
        let names_live = std::iter::once((command.to_string_lossy().into_owned(), Named::Argument))
            .chain(spec.args.iter().flat_map(|arg| {
                std::iter::once((arg.clone(), Named::Argument))
                    .chain(flag_value(arg).map(|value| (value, Named::FlagValue)))
            }))
            .any(|(name, named)| unbound(&grant, &name, named, &held.dir));
        if names_live {
            return refuse(
                self,
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    tr!(
                        "workbench-extensions-lsp-consent-snapshot-missing",
                        server = spec.name.as_str()
                    )
                    .to_string(),
                ),
            );
        }
        let inside = |name: &str, named| rebase(&grant, name, named, &held.dir);
        let bound = ServerSpec {
            command: inside(&command.to_string_lossy(), Named::Argument)
                .map_or(command, PathBuf::from),
            args: spec
                .args
                .iter()
                .map(|arg| {
                    if let Some(path) = inside(arg, Named::Argument) {
                        return path.to_string_lossy().into_owned();
                    }
                    if let Some((flag, value)) =
                        arg.strip_prefix('-').and_then(|flag| flag.split_once('='))
                        && let Some(path) = inside(value, Named::FlagValue)
                    {
                        return format!("-{flag}={}", path.display());
                    }
                    arg.clone()
                })
                .collect(),
            ..spec.clone()
        };
        let launched = self
            .check_files(&bound, root)
            .and_then(|()| self.inner.launch(&bound, root, cancel));
        let mut io = match launched {
            Ok(io) => io,
            Err(error) => {
                self.record(&spec.name, root, grant.invocation, None, cancel);
                return Err(error);
            }
        };
        let running = Some(grant.invocation.clone());
        let id = self.record(&spec.name, root, grant.invocation, running, cancel);
        io.process = Box::new(Tracked {
            inner: io.process,
            at: (spec.name.clone(), root.to_owned()),
            id,
            attempts: self.attempts.clone(),
            hold: Some(held.hold),
            snapshots: self.snapshots.clone(),
        });
        Ok(io)
    }
}

/// A gated launch's process, which marks its launch no longer running
/// when it's dropped.
struct Tracked {
    inner: Box<dyn ServerProcess>,
    at: (String, PathBuf),
    id: u64,
    attempts: Arc<Mutex<Attempts>>,
    /// Keeps its snapshot from being collected while it runs.
    hold: Option<Hold>,
    snapshots: Snapshots,
}

impl ServerProcess for Tracked {
    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        self.inner.exited()
    }

    fn kill(&mut self) {
        self.inner.kill();
    }

    fn pid(&self) -> Option<u32> {
        self.inner.pid()
    }
}

/// What a [`Tracked`] process is once its own has been dropped.
struct Gone;

impl ServerProcess for Gone {
    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        Box::pin(std::future::ready(ExitInfo::default()))
    }

    fn kill(&mut self) {}
}

impl Drop for Tracked {
    fn drop(&mut self) {
        if let Some(attempt) = lock(&self.attempts).last.get_mut(&self.at)
            && attempt.id == self.id
        {
            attempt.running = None;
        }
        // The process is torn down and reaped (its own destructor) before
        // its snapshot is let go, and only then collected.
        drop(std::mem::replace(&mut self.inner, Box::new(Gone)));
        self.hold = None;
        self.snapshots.collect_in_background();
    }
}

/// How a launch uses a name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    /// The executable, or an argument as a whole: a flag if it starts with
    /// `-`.
    Argument,
    /// The value of a `--flag=value`: a path however it starts.
    FlagValue,
}

/// Where `name`, a path in `grant`'s package, is in `snapshot`: the same
/// relative path, the package's root being the snapshot's. `None` if it
/// doesn't name a path inside the package.
fn rebase(grant: &Grant, name: &str, named: Named, snapshot: &Path) -> Option<PathBuf> {
    // As evaluation bound it in the snapshot, whatever the live directory
    // holds now.
    if let Some(hashed) = grant.invocation.script_hashes.get(name) {
        // By the spelling evaluation recorded (a symlink's own name, a path
        // through an alias of the package directory, a `..` after a
        // symlink), not the canonical target that was hashed: a symlinked
        // entrypoint then runs as itself, so what it finds relative to `$0`
        // is where it was written. The snapshot keeps its symlinks, so the
        // spelling reaches the file hashed. None is recorded when the
        // canonical path is the spelling.
        if let Some((_, spelled)) = hashed.split_once(SPELLING) {
            return Some(under(snapshot, spelled));
        }
        let recorded = hashed.split_once(' ')?.1;
        let recorded = Path::new(recorded);
        return Some(under(snapshot, recorded.strip_prefix(&grant.dir).ok()?));
    }
    let spelled = unrecorded_spelling(grant, name)?;
    let dot_dot = has_dot_dot(&spelled);
    let path = under(snapshot, spelled);
    // A path with `..` is bound whether or not the snapshot has it, as the
    // live directory may come to. A whole flag isn't a path (its value is
    // bound).
    let whole_flag = named == Named::Argument && name.starts_with('-');
    // An absolute name is the package's even if the file is gone from the
    // snapshot (it then fails there, not in the live directory).
    ((dot_dot && !whole_flag) || Path::new(name).is_absolute() || path.exists()).then_some(path)
}

/// How `name`, which evaluation recorded nothing for, is spelled in `grant`'s
/// package, `..` kept (it can't be settled without the files, so it's bound
/// as spelled and the snapshot resolves it, never collapsed). `None` if it
/// isn't a path inside the package, going by its spelling.
fn unrecorded_spelling(grant: &Grant, name: &str) -> Option<PathBuf> {
    if name.is_empty() || grant.invocation.script_hashes.contains_key(name) {
        return None;
    }
    let joined = grant.dir.join(name);
    let spelled = spell(joined.strip_prefix(&grant.dir).ok()?, |_| false)?;
    stays_inside(&spelled).then_some(spelled)
}

fn has_dot_dot(spelled: &Path) -> bool {
    spelled
        .components()
        .any(|part| part == Component::ParentDir)
}

/// Whether `name` is a path with `..` that [`rebase`] binds as spelled but
/// that, followed through the snapshot's links, ends outside it: a `..`
/// after a link applies to where the link leads, so `link/link/../../x` with
/// `link -> .` leaves the package though it never climbs out by its spelling.
fn escapes(grant: &Grant, name: &str, snapshot: &Path) -> bool {
    // Every spelling `rebase` can bind, a whole argument that starts with `-`
    // included: it binds one the snapshot has, and a link can lead out.
    let marked = grant
        .invocation
        .script_hashes
        .get(name)
        .filter(|hashed| hashed.starts_with(UNRESOLVED))
        .and_then(|hashed| hashed.split_once(SPELLING))
        .map(|(_, spelled)| PathBuf::from(spelled));
    let Some(spelled) = marked.or_else(|| unrecorded_spelling(grant, name)) else {
        return false;
    };
    has_dot_dot(&spelled) && link_escapes(snapshot, &grant.dir, snapshot, &spelled)
}

/// Whether a launch with `name` would reach the live directory or leave the
/// snapshot: an absolute path into the live package that [`rebase`] can't
/// bind, or a path that [`escapes`] it.
fn unbound(grant: &Grant, name: &str, named: Named, snapshot: &Path) -> bool {
    grant
        .invocation
        .script_hashes
        .get(name)
        .is_some_and(|hashed| hashed.starts_with(REFUSED))
        || (Path::new(name).starts_with(&grant.dir)
            && rebase(grant, name, named, snapshot).is_none())
        || escapes(grant, name, snapshot)
}
